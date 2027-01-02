// (large json! literals, such as the public settings in core.rs, need a deeper macro recursion than the default 128)
#![recursion_limit = "512"]

//! AUTEVICO Mediaverse Podcasts - a podcast player for the desktop (Windows, macOS, Linux) and Android, part of the AUTEVICO Mediaverse.
//!
//! Structure: the UI (folder ui/, plain HTML/CSS/JavaScript) runs in the WebView of the system; everything else runs here in Rust:
//! - core.rs: central state (database, settings, HTTP clients, folders); commands.rs: the interface to the UI (one command, 'call')
//! - db.rs: database schema and list queries; settings.rs: settings and their validation
//! - feedparse.rs: reading RSS/Atom feeds and OPML; feeds.rs: loading and storing feeds; updater.rs: updating podcasts
//! - downloads.rs: downloads and download rules; netkind.rs: kind of network connection (metered or not)
//! - directory.rs: Apple directory and Podcast Index; home.rs: the 'Recommendations' view; extras.rs: chapters and transcripts
//! - transcript.rs: reading and repairing transcripts; trindex.rs: search index of the transcripts (loaded in the background)
//! - cast.rs: Chromecast (device search, Cast protocol); mobile.rs: bridge to the native Android part (src-tauri/android)
//! - opml.rs: OPML import and export; media.rs: covers (podcasts-art protocol) and the local media server (also streams)
//! - bookmarks.rs: bookmarks with notes; auth.rs: logins of private feeds; backup.rs: backup and restore of all data
//! - platform.rs: menu, dialogs, notifications, taskbar progress, keeping the computer awake
//! - sync.rs: synchronisation across devices (folder / WordPress); wpsync.rs: storage on a WordPress website
//! - gpodder.rs: synchronisation with gpodder servers; syncctl.rs: control of all synchronisations
//! - secrets.rs: passwords in the key store of the system; candidates.rs: folders of sync services (iCloud, OneDrive, ...)
//! - update.rs: notice of a newer version; cleaner.rs: clean-up at the start; util.rs: small helpers

pub mod alternates;
pub mod auth;
pub mod backup;
pub mod bookmarks;
pub mod candidates;
pub mod cast;
pub mod cleaner;
pub mod appimport;
pub mod clips;
pub mod local;
pub mod toc;
pub mod notesexport;
pub mod podping;
pub mod carplay;
pub mod mychapters;
pub mod rhythm;
pub mod reminders;
pub mod shortcuts;
pub mod commands;
pub mod comments;
pub mod core;
pub mod db;
pub mod directory;
pub mod downloads;
pub mod extras;
pub mod feedparse;
pub mod feeds;
pub mod gpodder;
pub mod home;
pub mod media;
pub mod mobile;
pub mod netkind;
pub mod opml;
pub mod playlistshare;
pub mod platform;
pub mod planner;
pub mod podroll;
pub mod smartlist;
pub mod groups;
pub mod secrets;
pub mod settings;
pub mod sync;
pub mod syncctl;
pub mod transcript;
pub mod trindex;
pub mod update;
pub mod updater;
pub mod util;
pub mod whisper;
pub mod wpsync;

use crate::core::{Core, lock};
use std::sync::Arc;
use std::time::Duration;
use tauri::{Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};

/// Waits `secs` seconds and then runs `f` once (a timer of the start)
fn later<F, Fut>(core: &Arc<Core>, secs: u64, f: F)
where
    F: FnOnce(Arc<Core>) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let c = core.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(secs)).await;
        f(c).await;
    });
}

/// Runs `f` every `secs` seconds (the first time after `secs` seconds); a round that takes longer delays the next one instead of
/// overlapping with it
fn every<F, Fut>(core: &Arc<Core>, secs: u64, f: F)
where
    F: Fn(Arc<Core>) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let c = core.clone();
    tauri::async_runtime::spawn(async move {
        let mut iv = tokio::time::interval(Duration::from_secs(secs));
        iv.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        iv.tick().await; // (the first tick of an interval is immediate)
        loop {
            iv.tick().await;
            f(c.clone()).await;
        }
    });
}

/// The work of the start begins only when the first view is on screen (the UI reports it with 'app:startup'; at the latest after 15
/// seconds), because at the start the disk and the database belong to the window and the UI. Then follow: the update at startup
/// (after 2 s, if switched on), the synchronisation (3 s: its first round reads the files of the other devices and writes their changes
/// into the database), the clean-up of left-over files (5 s) and the Podping connection (6 s). Runs only once, whoever calls it first.
pub fn after_ui(core: &Arc<Core>) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        later(core, 2, |c| async move {
            let on = c.set().b("onStart");
            if on {
                updater::refresh_all(&c, false, true).await;
            }
        });
        later(core, 3, |c| async move { c.sync.start(&c).await });
        later(core, 5, |c| async move { cleaner::run(&c).await });
        // Podping (since 3.5.4): the stream of feed changes, while the setting is on
        later(core, 6, |c| async move { podping::start(&c) });
    });
}

/// Data folder: PODCASTS_DATA (for tests and portable use) or the data folder of the system for the program
fn data_dir(app: &tauri::AppHandle) -> std::path::PathBuf {
    match std::env::var_os("PODCASTS_DATA") {
        Some(d) if !d.is_empty() => d.into(),
        _ => app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("mediaverse-podcasts")),
    }
}

/// Address of the cover protocol as the WebView reaches it (Windows and Android reach custom protocols as http://<scheme>.localhost)
fn art_base() -> &'static str {
    if cfg!(any(windows, target_os = "android")) { "http://podcasts-art.localhost/" } else { "podcasts-art://localhost/" }
}

/// Is this address part of the program's own UI (and not a web page the UI must not navigate to)?
fn own_url(url: &tauri::Url) -> bool {
    match url.scheme() {
        "tauri" => true,
        "http" | "https" => url.host_str().is_some_and(|h| h == "tauri.localhost" || (cfg!(debug_assertions) && h == "localhost")),
        _ => false,
    }
}

/// Creates the main window. Navigation away from the UI is blocked (web links open in the browser instead). The script injected before
/// the UI loads tells it the operating system, the version and the addresses of the covers and of the media server (see ui/bridge.js).
fn create_window(app: &tauri::AppHandle, core: &Arc<Core>) -> tauri::Result<()> {
    let (port, secret) = lock(&core.art.media).clone().unwrap_or((0, String::new()));
    let init = format!(
        "window.__PODCASTS__ = {};",
        serde_json::json!({
            "platform": Core::platform_name(),
            "art": art_base(),
            "media": format!("http://127.0.0.1:{port}/{secret}/"),
            "version": core.version,
        })
    );
    let c2 = core.clone();
    #[allow(unused_mut)]
    let mut b = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .initialization_script(&init)
        .on_navigation(move |url| {
            let own = own_url(url);
            if !own && crate::feeds::is_web(url.as_str()) {
                platform::open_path(&c2, url.as_str());
            }
            own
        });
    // Title and size exist on the desktop only (on Android/iOS the WebView fills the screen)
    #[cfg(desktop)]
    {
        b = b.title(crate::core::APP_NAME).inner_size(1280.0, 820.0).min_inner_size(900.0, 600.0);
    }
    #[cfg(target_os = "macos")]
    {
        // The window content reaches up into the title bar (the UI leaves room for the window buttons on the left)
        b = b.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    }
    let _w = b.build()?;
    // Windows/Linux: with the tray icon and 'closeToTray' on, closing the window only hides it (playback goes on; the tray icon brings
    // it back, its menu quits)
    #[cfg(all(desktop, not(target_os = "macos")))]
    {
        let w2 = _w.clone();
        let c3 = core.clone();
        _w.on_window_event(move |e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e
                && platform::close_to_tray(&c3)
            {
                api.prevent_close();
                let _ = w2.hide();
            }
        });
    }
    // macOS: closing the window only hides it - playback goes on (as with Music or Podcasts by Apple); the Dock icon brings it back,
    // Cmd+Q quits
    #[cfg(target_os = "macos")]
    {
        let w2 = _w.clone();
        _w.on_window_event(move |e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w2.hide();
            }
        });
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();
    // Second program start: bring the existing window to the front instead (must be the first plugin)
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(core) = app.try_state::<Arc<Core>>() {
                core.show_window();
            }
        }));
        // Updates (see update.rs): the plugin with the built-in public key; the address is set per check
        builder = builder.plugin(tauri_plugin_updater::Builder::new().pubkey(update::PUBKEY.unwrap_or("")).build());
    }
    // Clicks in the menu bar (macOS; the menu exists on the desktop only)
    #[cfg(desktop)]
    {
        builder = builder.on_menu_event(|app, event| {
            if let Some(core) = app.try_state::<Arc<Core>>() {
                platform::menu_event(core.inner(), event.id().as_ref());
            }
        });
    }
    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        // Native Android part: media session, notification, Android Auto, widget, multicast (see mobile.rs; nothing on the desktop)
        .plugin(mobile::init())
        .invoke_handler(tauri::generate_handler![commands::call])
        // podcasts-art://localhost/?u=<image address>: the cached cover (loaded and resized on demand, see media.rs)
        .register_asynchronous_uri_scheme_protocol("podcasts-art", |ctx, request, responder| {
            let Some(core) = ctx.app_handle().try_state::<Arc<Core>>().map(|s| s.inner().clone()) else {
                responder.respond(tauri::http::Response::builder().status(503).body(Vec::new()).unwrap());
                return;
            };
            let uri = request.uri().to_string();
            tauri::async_runtime::spawn(async move { responder.respond(media::art_response(&core, &uri).await) });
        })
        .setup(|app| {
            let handle = app.handle().clone();
            let core = Core::new(handle.clone(), data_dir(&handle))?;
            app.manage(core.clone());
            // Downloads that were running when the program ended are not running any more
            core.db.w(|c| db::exec(c, "UPDATE episodes SET dl_state=NULL WHERE dl_state IN ('queued','downloading')", []))?;
            // The media server must run before the window loads (its address is injected into the UI)
            let ms = tauri::async_runtime::block_on(media::start_media_server(core.clone()))?;
            *lock(&core.art.media) = Some(ms);
            if platform::mac_menu() {
                platform::build_menu(&core);
            }
            create_window(&handle, &core)?;
            mobile::start(&core);
            platform::apply_theme(&core);
            // The tray icon (if switched on; its texts follow when the UI sends them)
            platform::update_tray(&core);
            // At the latest 15 seconds after the start the work of the start begins, even if the UI did not report (see after_ui)
            later(&core, 15, |c| async move { after_ui(&c) });
            // The automatic update: checked every minute whether its interval has elapsed
            every(&core, 60, |c| async move { updater::auto_refresh_tick(&c).await });
            // reminders 'Listen later' (since 3.5.5, see reminders.rs) - also those that came due while the program was closed
            // (debug builds: PODCASTS_REMIND_SECS shortens the check for the end-to-end test)
            let remind_secs = if cfg!(debug_assertions) { std::env::var("PODCASTS_REMIND_SECS").ok().and_then(|v| v.parse().ok()).filter(|s| *s >= 1) } else { None };
            every(&core, remind_secs.unwrap_or(60), |c| async move { reminders::tick(&c).await });
            // Notice of a newer version: first check 15 seconds after the start, then every hour (tick() checks at most once a day)
            later(&core, 15, |c| async move { update::tick(&c).await });
            every(&core, 3600, |c| async move { update::tick(&c).await });
            // Download rules: 20 seconds after the start and every 10 minutes; waiting automatic downloads are checked every minute
            later(&core, 20, |c| async move { downloads::apply_rules(&c).await });
            every(&core, 600, |c| async move { downloads::apply_rules(&c).await });
            every(&core, 60, |c| async move {
                downloads::pump_pending(&c).await;
                // (since 3.5.6: 'Up next' downloaded ahead, see downloads::queue_prefetch)
                downloads::queue_prefetch(&c).await;
            });
            // gpodder: checked every minute whether a round is due
            every(&core, 60, |c| async move { c.sync.gp.tick(&c).await });
            // Automatic backups (if switched on): checked 2 minutes after the start, then every 6 hours (one a week, see backup.rs)
            later(&core, 120, |c| async move {
                backup::auto_tick(&c).await;
                every(&c, 6 * 3600, |c| async move { backup::auto_tick(&c).await });
            });
            // Transcripts for the search: loaded in the background, first 90 seconds after the start, then every minute (see trindex.rs)
            later(&core, 90, |c| async move {
                every(&c, 60, |c| async move { trindex::tick(&c).await });
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building the program");
    // With a synchronisation switched on, the own sync files are written before quitting (at most 3 seconds, see SyncCtl::flush), so
    // that the other devices get the last changes
    let flushed = std::sync::atomic::AtomicBool::new(false);
    app.run(move |app, event| match event {
        RunEvent::ExitRequested { .. } => {
            if !flushed.swap(true, std::sync::atomic::Ordering::SeqCst)
                && let Some(core) = app.try_state::<Arc<Core>>()
            {
                let core = core.inner().clone();
                tauri::async_runtime::block_on(async { core.sync.flush(&core).await });
                // A downloaded update is installed now (see update.rs)
                update::install_on_exit(&core);
            }
        }
        // macOS: click on the Dock icon while the window is hidden
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            if let Some(core) = app.try_state::<Arc<Core>>() {
                core.show_window();
            }
        }
        _ => {}
    });
}
