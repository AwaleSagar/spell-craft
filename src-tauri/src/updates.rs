//! About and Check for Updates.
//!
//! Every copy reads the version in the latest public release. What happens next
//! depends on where the copy came from. The Mac app downloads the update, checks
//! its signature and installs it. The Microsoft Store updates its own copies, and
//! other Windows copies open the download page. Nothing installs until the user asks.

use crate::commands::AppState;
use crate::locks::Lock;
use crate::ui::{self, MAIN};
use semver::Version;
use serde::Serialize;
use std::{
    sync::{Mutex, OnceLock},
    thread,
    time::{Duration, SystemTime},
};
use tauri::{menu::MenuItem, AppHandle, Emitter, Manager, Wry};
use ts_rs::TS;

const REPO: &str = "https://github.com/AwaleSagar/spell-craft";
/// Written by `scripts/release.mjs`. GitHub serves the newest published release here.
const FEED: &str = "https://github.com/AwaleSagar/spell-craft/releases/latest/download/latest.json";
const MAX_FEED: usize = 64 * 1024;
const CHECK_LIMIT: Duration = Duration::from_secs(20);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const CHECK_FAILED: &str = "Couldn’t check for updates. Try again later.";
const INSTALL_FAILED: &str = "Couldn’t install the update. Try again or download it.";

#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
pub enum UpdatePhase {
    #[default]
    Idle,
    Checking,
    /// This is the newest version.
    Current,
    Available,
    Installing,
    /// Installed. The new version starts after a restart.
    Ready,
    Failed,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq, TS)]
pub struct Update {
    phase: UpdatePhase,
    /// The newer version, once one is found.
    version: String,
    /// Download progress, when the size is known.
    percent: Option<u8>,
    error: String,
}

impl Update {
    fn failed(version: String, error: &str) -> Self {
        Self {
            phase: UpdatePhase::Failed,
            version,
            error: error.into(),
            ..Self::default()
        }
    }
}

/// What the About page shows.
#[derive(Serialize, TS)]
pub struct About {
    version: String,
    /// The operating system and processor, for bug reports.
    system: String,
    /// The Microsoft Store installed this copy and updates it.
    store: bool,
    /// This copy can install an update itself.
    installs: bool,
    update: Update,
}

#[derive(Default)]
pub struct Updates {
    state: Mutex<Update>,
    menu: OnceLock<MenuItem<Wry>>,
}

impl Updates {
    /// Starts a check and returns the state to go back to if it fails quietly.
    /// None while a check or an install is under way, or an update awaits a restart.
    fn begin_check(&self) -> Option<Update> {
        let mut state = self.state.guard();
        if matches!(
            state.phase,
            UpdatePhase::Checking | UpdatePhase::Installing | UpdatePhase::Ready
        ) {
            return None;
        }
        Some(std::mem::replace(
            &mut *state,
            Update {
                phase: UpdatePhase::Checking,
                ..Update::default()
            },
        ))
    }

    /// The version to install, if there is one and nothing else is under way.
    fn begin_install(&self) -> Option<String> {
        let mut state = self.state.guard();
        if !matches!(state.phase, UpdatePhase::Available | UpdatePhase::Failed)
            || state.version.is_empty()
        {
            return None;
        }
        state.phase = UpdatePhase::Installing;
        state.percent = None;
        state.error.clear();
        Some(state.version.clone())
    }
}

/// The state after a check that found `latest`.
fn found(current: &Version, latest: &str) -> Result<Update, String> {
    let latest = Version::parse(latest).map_err(|e| format!("bad version {latest:?}: {e}"))?;
    Ok(if latest > *current {
        Update {
            phase: UpdatePhase::Available,
            version: latest.to_string(),
            ..Update::default()
        }
    } else {
        Update {
            phase: UpdatePhase::Current,
            ..Update::default()
        }
    })
}

async fn latest() -> Result<String, String> {
    let mut response = reqwest::Client::builder()
        .timeout(CHECK_LIMIT)
        .build()
        .map_err(|e| e.to_string())?
        .get(FEED)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_FEED {
            return Err("the update feed is too long".into());
        }
    }
    let feed: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    Ok(feed["version"]
        .as_str()
        .ok_or("the update feed has no version")?
        .to_owned())
}

fn publish(app: &AppHandle, next: Update) {
    let updates = app.state::<Updates>();
    *updates.state.guard() = next.clone();
    if let Some(item) = updates.menu.get() {
        let label = match next.phase {
            UpdatePhase::Available => crate::native::update_label(&next.version),
            UpdatePhase::Ready => crate::native::RESTART_LABEL.into(),
            _ => crate::native::CHECK_UPDATES_LABEL.into(),
        };
        ui::check("rename the update menu item", item.set_text(label));
    }
    ui::check("show the update", app.emit_to(MAIN, "update", next));
}

/// Looks for a newer version. A check the user didn't ask for fails quietly.
pub async fn check(app: AppHandle, asked: bool) {
    let Some(before) = app.state::<Updates>().begin_check() else {
        return;
    };
    let checking = app.state::<Updates>().state.guard().clone();
    publish(&app, checking);
    let current = app.package_info().version.clone();
    let next = match latest().await.and_then(|v| found(&current, &v)) {
        Ok(next) => next,
        Err(e) => {
            log::warn!("Could not check for updates: {e}");
            if asked {
                Update::failed(String::new(), CHECK_FAILED)
            } else {
                before
            }
        }
    };
    if next.phase == UpdatePhase::Available {
        log::info!("Spellcraft {} is available", next.version);
    }
    publish(&app, next);
}

/// Installs the update found by `check`, or opens its download page.
pub async fn install(app: AppHandle) {
    if !installs(&app) {
        let version = app.state::<Updates>().state.guard().version.clone();
        open(&app, &release_page(&version));
        return;
    }
    let Some(version) = app.state::<Updates>().begin_install() else {
        return;
    };
    let progress = {
        let (app, version) = (app.clone(), version.clone());
        move |percent| {
            publish(
                &app,
                Update {
                    phase: UpdatePhase::Installing,
                    version: version.clone(),
                    percent,
                    ..Update::default()
                },
            )
        }
    };
    progress(None);
    let next = match download(&app, progress).await {
        Ok(version) => {
            log::info!("Installed Spellcraft {version}; waiting for a restart");
            Update {
                phase: UpdatePhase::Ready,
                version,
                ..Update::default()
            }
        }
        Err(e) => {
            log::error!("Could not install the update: {e}");
            Update::failed(version, INSTALL_FAILED)
        }
    };
    publish(&app, next);
}

/// Downloads the update, checks that it was signed with Spellcraft's update key
/// for the announced version, and replaces the app. Returns the installed version.
#[cfg(target_os = "macos")]
async fn download(app: &AppHandle, progress: impl Fn(Option<u8>)) -> Result<String, String> {
    use tauri_plugin_updater::UpdaterExt;
    let feed = tauri::Url::parse(FEED).map_err(|e| e.to_string())?;
    let update = app
        .updater_builder()
        .endpoints(vec![feed])
        .and_then(|b| b.build())
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or("the update is no longer offered")?;
    let (mut done, mut shown) = (0u64, None);
    update
        .download_and_install(
            |chunk, total| {
                done += chunk as u64;
                let percent = percent(done, total);
                if percent != shown {
                    shown = percent;
                    progress(percent);
                }
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(update.version.clone())
}
#[cfg(not(target_os = "macos"))]
async fn download(_: &AppHandle, _: impl Fn(Option<u8>)) -> Result<String, String> {
    Err("this copy can't install updates itself".into())
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn percent(done: u64, total: Option<u64>) -> Option<u8> {
    let total = total.filter(|t| *t > 0)?;
    Some((done.saturating_mul(100) / total).min(100) as u8)
}

/// Only the Mac app installs updates, and only when built with a public update
/// key to check them against.
fn installs(app: &AppHandle) -> bool {
    cfg!(target_os = "macos")
        && app
            .config()
            .plugins
            .0
            .get("updater")
            .and_then(|c| c["pubkey"].as_str())
            .is_some_and(|key| !key.is_empty())
}

fn open(app: &AppHandle, url: &str) {
    app.state::<AppState>().desktop.open_url(url)
}

fn release_page(version: &str) -> String {
    match Version::parse(version) {
        Ok(v) => format!("{REPO}/releases/tag/v{v}"),
        Err(_) => format!("{REPO}/releases/latest"),
    }
}

/// Opens one of the About page's links.
pub fn open_link(app: &AppHandle, name: &str) -> Result<(), String> {
    let url = match name {
        "website" => REPO.into(),
        "notes" => release_page(&app.package_info().version.to_string()),
        "update_notes" => release_page(&app.state::<Updates>().state.guard().version),
        "privacy" => format!("{REPO}#privacy"),
        "support" => format!("{REPO}/issues"),
        _ => return Err("Unknown link.".into()),
    };
    open(app, &url);
    Ok(())
}

/// The menu's update item: opens the Store, or shows About and acts from there.
pub fn from_menu(app: &AppHandle) {
    if let Some(page) = app.state::<AppState>().desktop.store_page() {
        open(app, page);
        return;
    }
    show_about(app);
    // An update that is already found or installed waits for the user's choice.
    let phase = app.state::<Updates>().state.guard().phase;
    if !matches!(phase, UpdatePhase::Available | UpdatePhase::Ready) {
        tauri::async_runtime::spawn(check(app.clone(), true));
    }
}

pub fn show_about(app: &AppHandle) {
    ui::show_settings(app);
    ui::check("show About", app.emit_to(MAIN, "about", ()));
}

pub fn about(app: &AppHandle) -> About {
    About {
        version: app.package_info().version.to_string(),
        system: system(),
        store: app.state::<AppState>().desktop.store_page().is_some(),
        installs: installs(app),
        update: app.state::<Updates>().state.guard().clone(),
    }
}

/// For example "macOS 27.3 (aarch64)" or "Windows 11 Pro 10.0.26100 (x86_64)".
fn system() -> String {
    let os = os_info::get();
    let name = if cfg!(target_os = "macos") {
        "macOS"
    } else {
        // Windows 11 still calls itself version 10.0, so the edition matters.
        os.edition().unwrap_or("Windows")
    };
    format!("{name} {} ({})", os.version(), std::env::consts::ARCH)
}

pub fn version_info(app: &AppHandle) -> String {
    format!("Spellcraft {} on {}", app.package_info().version, system())
}

/// Whether a day has passed since the last automatic check. A clock that moved
/// backwards counts as a day.
fn due(last: Option<SystemTime>, now: SystemTime) -> bool {
    last.is_none_or(|t| now.duration_since(t).map_or(true, |d| d >= DAY))
}

/// Keeps the menu item to rename, and checks once a day while the setting is on.
pub fn setup(app: &AppHandle, menu: MenuItem<Wry>) {
    let _ = app.state::<Updates>().menu.set(menu);
    // Development builds are always older or newer than the release.
    if cfg!(debug_assertions) || app.state::<AppState>().desktop.store_page().is_some() {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        let mut last = None;
        thread::sleep(Duration::from_secs(15));
        loop {
            let on = app.state::<AppState>().prefs.read(|p| p.update_checks);
            let now = SystemTime::now();
            if on && due(last, now) {
                last = Some(now);
                tauri::async_runtime::block_on(check(app.clone(), false));
            }
            // Sleep can stretch while the computer is asleep, so look often.
            thread::sleep(Duration::from_secs(60 * 60));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_newer_version_is_offered() {
        let current = Version::new(0, 9, 0);
        let phase = |v: &str| found(&current, v).unwrap().phase;
        assert_eq!(phase("0.10.0"), UpdatePhase::Available);
        assert_eq!(phase("0.9.0"), UpdatePhase::Current);
        assert_eq!(phase("0.8.9"), UpdatePhase::Current);
        assert_eq!(found(&current, "1.0.0").unwrap().version, "1.0.0");
        for bad in ["", "latest", "v1.0.0", "1.0.0/../../evil"] {
            assert!(found(&current, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn one_check_or_install_runs_at_a_time() {
        let updates = Updates::default();
        assert_eq!(updates.begin_install(), None);
        assert_eq!(updates.begin_check(), Some(Update::default()));
        assert_eq!(updates.begin_check(), None);
        assert_eq!(updates.begin_install(), None);

        *updates.state.guard() = found(&Version::new(0, 1, 0), "0.2.0").unwrap();
        assert_eq!(updates.begin_install().as_deref(), Some("0.2.0"));
        assert_eq!(updates.begin_install(), None);
        assert_eq!(updates.begin_check(), None);

        // A failed install can be tried again. A failed check has nothing to install.
        *updates.state.guard() = Update::failed("0.2.0".into(), INSTALL_FAILED);
        assert_eq!(updates.begin_install().as_deref(), Some("0.2.0"));
        *updates.state.guard() = Update::failed(String::new(), CHECK_FAILED);
        assert_eq!(updates.begin_install(), None);

        updates.state.guard().phase = UpdatePhase::Ready;
        assert_eq!(updates.begin_check(), None);
    }

    #[test]
    fn automatic_checks_run_once_a_day() {
        let now = SystemTime::now();
        assert!(due(None, now));
        assert!(!due(Some(now), now + DAY / 2));
        assert!(due(Some(now), now + DAY));
        assert!(due(Some(now + DAY), now));
    }

    #[test]
    fn the_system_names_its_version() {
        println!("{}", system());
        assert!(system().starts_with(if cfg!(windows) { "Windows " } else { "macOS " }));
        assert!(system().ends_with(&format!("({})", std::env::consts::ARCH)));
    }

    #[test]
    fn progress_and_release_pages() {
        assert_eq!(percent(50, Some(200)), Some(25));
        assert_eq!(percent(300, Some(200)), Some(100));
        assert_eq!(percent(50, None), None);
        assert_eq!(percent(50, Some(0)), None);
        assert!(release_page("0.4.0").ends_with("/releases/tag/v0.4.0"));
        assert!(release_page("").ends_with("/releases/latest"));
    }
}
