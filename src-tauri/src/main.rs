#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Composition root: builds the modules, wires them to Tauri, and owns the tray.
//! Behaviour lives in the modules: `session` (the Rewrite lifecycle),
//! `preferences`, `credentials`, `openrouter`, and the platform adapter behind
//! `desktop::Desktop`.

mod commands;
mod credentials;
mod desktop;
mod locks;
mod openrouter;
mod preferences;
mod session;
mod ui;
mod updates;

// The one place the platform is chosen. Each adapter implements `desktop::Desktop`.
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod native;
#[cfg(windows)]
#[path = "windows.rs"]
mod native;

use commands::AppState;
use desktop::{DesktopEvent, Events};
use preferences::{Loaded, Preferences};
use session::{Phase, Rewrites, Trigger, View};
use std::sync::{Arc, OnceLock};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use ui::POPUP;

/// Panics are logged before the default handler runs, so a crash leaves a trace
/// in the log file. Prompt text is never logged.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("Spellcraft panicked: {info}");
        default(info);
    }));
}

fn main() {
    log_panics();
    let handle: Arc<OnceLock<AppHandle>> = Arc::default();
    let desktop = native::adapter();
    let prefs = Arc::new(Preferences::default());
    let openrouter = Arc::new(openrouter::OpenRouter::new());
    let publish = {
        let handle = handle.clone();
        Arc::new(move |view: &View| {
            if let Some(app) = handle.get() {
                ui::check("update the popup", app.emit_to(POPUP, "rewrite", view));
                if view.direct && matches!(view.phase, Phase::Ready | Phase::Error) {
                    // The session is locked here. Finish from the main thread, later.
                    let (app, id) = (app.clone(), view.id);
                    tauri::async_runtime::spawn(async move {
                        let a = app.clone();
                        ui::check(
                            "finish the replacement",
                            app.run_on_main_thread(move || ui::finish_direct(&a, id)),
                        );
                    });
                }
            }
        })
    };
    let rewrites = Arc::new(Rewrites::new(
        desktop.clone(),
        prefs.clone(),
        openrouter.clone(),
        publish,
    ));

    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    let app = builder
        // A second launch focuses Settings in the running copy instead of
        // starting another that cannot register the shortcut.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            log::info!("Another launch was redirected to the running copy");
            ui::show_settings(app)
        }))
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                .max_file_size(1_000_000)
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepOne)
                .build(),
        )
        // WebView2 can issue settings/status IPC while the second window
        // is still being created, before Tauri calls the app setup hook.
        .manage(AppState {
            desktop: desktop.clone(),
            prefs: prefs.clone(),
            rewrites: rewrites.clone(),
            openrouter,
        })
        .manage(updates::Updates::default())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg("--login")
                .build(),
        )
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, pressed, event| {
                    if event.state() == ShortcutState::Pressed {
                        let a = app.clone();
                        let prefs = app.state::<AppState>().prefs.get();
                        let is = |saved: &str| {
                            saved.parse::<Shortcut>().is_ok_and(|keys| keys == *pressed)
                        };
                        let direct = is(&prefs.replace_shortcut) && !is(&prefs.shortcut);
                        ui::check(
                            "handle the shortcut",
                            app.run_on_main_thread(move || {
                                if direct {
                                    ui::replace_selection(&a)
                                } else {
                                    ui::open_popup(&a, Trigger::Shortcut)
                                }
                            }),
                        );
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            commands::settings,
            commands::configure,
            commands::credits,
            commands::status,
            commands::act,
            commands::manual,
            commands::hide_settings,
            commands::accent_colors,
            commands::about,
            commands::about_action,
        ])
        .setup(move |app| {
            let a = app.handle();
            let _ = handle.set(a.clone());
            log::info!("Spellcraft {} starting", a.package_info().version);
            match prefs.load(a.path().app_config_dir()?.join("preferences.json")) {
                Loaded::Recovered(backup) => log::warn!(
                    "Preferences were damaged; defaults loaded and the old file kept at {}",
                    backup.display()
                ),
                Loaded::Unreadable => {
                    log::error!("Preferences could not be read; changes will not be saved")
                }
                Loaded::Fresh | Loaded::Read => (),
            }
            let p = prefs.get();
            let events: Events = {
                let a = a.clone();
                let prefs = prefs.clone();
                Arc::new(move |event| match event {
                    DesktopEvent::Activate => ui::open_popup(&a, Trigger::Button),
                    DesktopEvent::Invalidate => rewrites.invalidate(),
                    DesktopEvent::AccessGranted => {
                        log::info!("Access to other apps: all");
                        prefs.should_ask_access(true);
                        ui::refresh_settings(&a)
                    }
                })
            };
            desktop.setup(a, p.floating, events);
            let register = |shortcut: &str| match a.global_shortcut().register(shortcut) {
                Ok(()) => true,
                Err(e) => {
                    log::warn!("Could not register the shortcut {shortcut}: {e}");
                    false
                }
            };
            let registered = register(&p.shortcut);
            // Settings says so if this one is taken. It does not open for that.
            register(&p.replace_shortcut);
            let new = MenuItem::with_id(a, "new", native::NEW_PROMPT_LABEL, true, None::<&str>)?;
            let settings = MenuItem::with_id(a, "settings", "Settings…", true, None::<&str>)?;
            let quit = MenuItem::with_id(a, "quit", "Quit Spellcraft", true, None::<&str>)?;
            let about = MenuItem::with_id(a, "about", "About Spellcraft", true, None::<&str>)?;
            let update =
                MenuItem::with_id(a, "update", native::CHECK_UPDATES_LABEL, true, None::<&str>)?;
            let line = || PredefinedMenuItem::separator(a);
            let menu = Menu::with_items(
                a,
                &[&new, &settings, &line()?, &about, &update, &line()?, &quit],
            )?;
            updates::setup(a, update);
            desktop
                .tray_icon(TrayIconBuilder::new())?
                .tooltip("Spellcraft")
                .menu(&menu)
                .on_menu_event(|app, e| match e.id().as_ref() {
                    "new" => ui::open_popup(app, Trigger::Manual),
                    "settings" => ui::show_settings(app),
                    "about" => updates::show_about(app),
                    "update" => updates::from_menu(app),
                    "quit" => app.exit(0),
                    _ => (),
                })
                .build(a)?;
            if !p.onboarded || !registered || !std::env::args().any(|a| a == "--login") {
                ui::show_settings(a)
            }
            let access = desktop.accessibility();
            log::info!(
                "Access to other apps: {}",
                match (access, desktop.some_apps_only()) {
                    (true, _) => "all",
                    (_, true) => "some",
                    _ => "off",
                }
            );
            if prefs.should_ask_access(access) {
                // Newer macOS versions may show no request at all, so show the steps too.
                if desktop.scoped_access() {
                    ui::show_settings(a)
                }
                desktop.ask_access()
            }
            Ok(())
        })
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                if w.label() == POPUP {
                    ui::close_popup(w.app_handle())
                } else {
                    ui::hide_settings(w.app_handle());
                }
            }
        })
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(e) => {
            log::error!("Cannot start Spellcraft: {e}");
            eprintln!("Cannot start Spellcraft: {e}");
            std::process::exit(1);
        }
    };
    app.run(|_app, _event| {
        // The Dock icon was clicked while Spellcraft was running (macOS only).
        #[cfg(target_os = "macos")]
        if matches!(_event, tauri::RunEvent::Reopen { .. }) {
            ui::show_settings(_app)
        }
    })
}
