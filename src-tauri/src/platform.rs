//! Integration with the operating system: progress of the downloads on the taskbar button / Dock icon, keeping the computer awake, the
//! menu bar of macOS, the icon in the system tray / menu bar (since 3.5.0), the color scheme of the window, notifications and the system dialogs (open/save files, choose folders).
//!
//! Playback controls outside the window (media keys, the media overlay of Windows, 'Now Playing' of macOS, MPRIS on Linux) come from the
//! Media Session API of the WebView, which the UI fills (navigator.mediaSession in app.js) - no code of its own is needed here.

#[cfg(desktop)]
use crate::core::APP_NAME;
use crate::core::{Core, lock};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::Manager;
// Menu bar and taskbar progress exist on the desktop only (Android/iOS have neither)
#[cfg(desktop)]
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
#[cfg(desktop)]
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri_plugin_dialog::DialogExt;

/// English texts of the menu (used until the UI sends the texts of the chosen language, see 'menu:labels')
const MENU_EN: [(&str, &str); 52] = [
    ("about", "About AUTEVICO Mediaverse Podcasts"), ("settings", "Settings…"), ("hide", "Hide Podcasts"), ("hideOthers", "Hide Others"),
    ("showAll", "Show All"), ("quit", "Quit Podcasts"), ("file", "File"), ("addFeed", "Add Feed…"), ("import", "Import OPML…"),
    ("export", "Export OPML…"), ("refresh", "Refresh All"), ("close", "Close Window"), ("edit", "Edit"), ("undo", "Undo"), ("redo", "Redo"),
    ("cut", "Cut"), ("copy", "Copy"), ("paste", "Paste"), ("selectAll", "Select All"), ("view", "View"), ("nowplaying", "Now Playing"),
    ("home", "Recommendations"), ("discover", "Discover"), ("shows", "Shows"), ("latest", "Latest Episodes"), ("playlists", "Playlists"),
    ("saved", "Saved"), ("downloads", "Downloads"), ("history", "History"), ("review", "Year in Review"), ("search", "Search"),
    ("stats", "Statistics"), ("fullscreen", "Enter Full Screen"), ("playback", "Playback"), ("playPause", "Play/Pause"), ("back", "Skip Back"),
    ("fwd", "Skip Forward"), ("window", "Window"), ("minimize", "Minimize"), ("zoom", "Zoom"), ("front", "Bring All to Front"), ("help", "Help"),
    ("helpItem", "AUTEVICO Mediaverse Podcasts Help"), ("services", "Services"), ("transcripts", "Transcripts"), ("bookmarks", "Bookmarks"),
    ("favorites", "Favorites"),
    // (the menu of the tray icon, since 3.5.0)
    ("trayShow", "Show Window"), ("trayPlay", "Play"), ("trayPause", "Pause"), ("trayIdle", "Nothing playing"), ("mini", "Mini Player"),
];

/// State of the menu: texts and the switches that show or hide entries
#[derive(Clone)]
struct MenuState {
    labels: std::collections::HashMap<String, String>,
    discover_on: bool,
    home_on: bool,
    history_on: bool,
    stats: bool,
    review: bool,
}

impl Default for MenuState {
    fn default() -> Self {
        MenuState {
            labels: MENU_EN.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            discover_on: true,
            home_on: true,
            history_on: true,
            stats: true,
            review: false,
        }
    }
}

/// State of the system integration
#[derive(Default)]
pub struct Platform {
    menu: Mutex<MenuState>,
    /// Active while an episode plays or downloads run (see keep_awake; desktop only - on Android the media playback of the WebView
    /// keeps the device from sleeping while audio plays)
    #[cfg(desktop)]
    awake: Mutex<Option<keepawake::KeepAwake>>,
    /// The tray icon (see update_tray): what it shows now
    tray: Mutex<TrayState>,
    /// The window as it was before the mini player (see set_mini); None = not in the mini player
    #[cfg(desktop)]
    mini: Mutex<Option<MiniPrev>>,
}

/// Size, position and state of the window before it became the mini player (restored when it leaves it)
#[cfg(desktop)]
struct MiniPrev {
    size: Option<tauri::PhysicalSize<u32>>,
    pos: Option<tauri::PhysicalPosition<i32>>,
    maximized: bool,
}

/// The mini player (since 3.5.0): the main window becomes small (420 x 150), stays in front of other windows and moves to the bottom
/// right corner of its screen; the UI shows only the player then (class 'mini', see app.js). Off again: size, position and a maximised
/// state come back. The playback is not interrupted - it is the same window. Returns whether the window is the mini player now.
/// (desktop only; Android/iOS always false)
#[cfg(mobile)]
pub fn set_mini(_core: &Arc<Core>, _on: bool) -> bool {
    false
}
#[cfg(desktop)]
pub fn set_mini(core: &Arc<Core>, on: bool) -> bool {
    use tauri::{LogicalSize, PhysicalPosition};
    let Some(w) = core.app.get_webview_window("main") else { return false };
    let mut prev = lock(&core.platform.mini);
    if on && prev.is_none() {
        let maximized = w.is_maximized().unwrap_or(false);
        *prev = Some(MiniPrev { size: w.inner_size().ok(), pos: w.outer_position().ok(), maximized });
        let _ = w.set_fullscreen(false);
        if maximized {
            let _ = w.unmaximize();
        }
        let (mw, mh) = (420.0, 150.0);
        let _ = w.set_min_size(Some(LogicalSize::new(320.0, 130.0)));
        let _ = w.set_size(LogicalSize::new(mw, mh));
        let _ = w.set_always_on_top(true);
        // Bottom right of the usable area of the screen (without the taskbar / Dock), 24 points from its edges
        if let Ok(Some(m)) = w.current_monitor() {
            let a = m.work_area();
            let f = m.scale_factor();
            let (ww, wh) = w.outer_size().map(|s| (s.width as f64, s.height as f64)).unwrap_or((mw * f, mh * f));
            let x = a.position.x as f64 + a.size.width as f64 - ww - 24.0 * f;
            let y = a.position.y as f64 + a.size.height as f64 - wh - 24.0 * f;
            let _ = w.set_position(PhysicalPosition::new(x.max(a.position.x as f64) as i32, y.max(a.position.y as f64) as i32));
        }
    } else if !on && let Some(p) = prev.take() {
        let _ = w.set_always_on_top(false);
        let _ = w.set_min_size(Some(LogicalSize::new(900.0, 600.0)));
        if let Some(sz) = p.size {
            let _ = w.set_size(sz);
        }
        if let Some(pos) = p.pos {
            let _ = w.set_position(pos);
        }
        if p.maximized {
            let _ = w.maximize();
        }
    }
    prev.is_some()
}

/// State of the tray icon: the loaded episode and whether it plays (from the UI, see 'app:playing'), and the contents the icon was last
/// built with (to rebuild its menu only when something changed)
#[derive(Default)]
#[cfg_attr(mobile, allow(dead_code))] // (only read by the tray icon of the desktop)
struct TrayState {
    title: String,
    playing: bool,
    built: Option<String>,
}

/// The UI reports the loaded episode (its title, empty = none) and whether it plays: updates the tray icon
pub fn set_now_playing(core: &Arc<Core>, title: &str, playing: bool) {
    {
        let mut t = lock(&core.platform.tray);
        t.title = title.chars().take(80).collect();
        t.playing = playing;
    }
    update_tray(core);
}

/// The icon in the system tray (Windows: notification area; Linux: the indicator area of the desktop; macOS: an extra in the menu bar),
/// shown while the setting 'tray' is on. Its menu: the loaded episode (as a disabled line), play/pause, skip back/forward, the mini
/// player, show the window and quit. Its clicks arrive like clicks of the menu bar (menu_event); a left click on the icon itself brings
/// the window to the front (Windows; Linux and macOS open the menu). The menu is rebuilt only when its contents changed.
/// (no-op on Android/iOS)
#[cfg(mobile)]
pub fn update_tray(_core: &Arc<Core>) {}
#[cfg(desktop)]
pub fn update_tray(core: &Arc<Core>) {
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    const ID: &str = "podcasts";
    let app = &core.app;
    if !core.set().b("tray") {
        lock(&core.platform.tray).built = None;
        let _ = app.remove_tray_by_id(ID);
        return;
    }
    let labels = lock(&core.platform.menu).labels.clone();
    let l = |k: &str| labels.get(k).cloned().unwrap_or_default();
    let (title, playing) = {
        let t = lock(&core.platform.tray);
        (t.title.clone(), t.playing)
    };
    // The contents: when they are the same as last time, nothing is to be done
    let sig = format!("{title}\u{1}{playing}\u{1}{}", labels.values().map(String::as_str).collect::<Vec<_>>().join("\u{1}"));
    if app.tray_by_id(ID).is_some() && lock(&core.platform.tray).built.as_deref() == Some(sig.as_str()) {
        return;
    }
    let menu = (|| -> tauri::Result<Menu<tauri::Wry>> {
        let item = |id: &str, text: String, on: bool| MenuItemBuilder::with_id(id, text).enabled(on).build(app);
        let has = !title.is_empty();
        MenuBuilder::new(app)
            .item(&item("trayNow", if has { title.clone() } else { l("trayIdle") }, false)?)
            .item(&PredefinedMenuItem::separator(app)?)
            .item(&item("playPause", l(if playing { "trayPause" } else { "trayPlay" }), has)?)
            .item(&item("back", l("back"), has)?)
            .item(&item("fwd", l("fwd"), has)?)
            .item(&PredefinedMenuItem::separator(app)?)
            .item(&item("mini", l("mini"), true)?)
            .item(&item("front", l("trayShow"), true)?)
            .item(&PredefinedMenuItem::separator(app)?)
            .item(&item("quitApp", l("quit"), true)?)
            .build()
    })();
    let Ok(menu) = menu else { return };
    let tip = if title.is_empty() { APP_NAME.to_string() } else { format!("{APP_NAME}\n{title}") };
    if let Some(tray) = app.tray_by_id(ID) {
        let _ = tray.set_menu(Some(menu));
        let _ = tray.set_tooltip(Some(&tip));
    } else {
        let mut b = TrayIconBuilder::with_id(ID)
            .menu(&menu)
            .tooltip(&tip)
            // (Windows: the left button brings the window to the front, the right one opens the menu; macOS opens the menu with either)
            .show_menu_on_left_click(cfg!(target_os = "macos"))
            .on_tray_icon_event(|tray, e| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e
                    && let Some(core) = tray.app_handle().try_state::<Arc<Core>>()
                {
                    core.show_window();
                }
            });
        if let Some(icon) = app.default_window_icon() {
            b = b.icon(icon.clone());
        }
        // (fails where the desktop has no tray, e.g. some Linux desktops without an indicator extension: the program goes on without it)
        if b.build(app).is_err() {
            return;
        }
    }
    lock(&core.platform.tray).built = Some(sig);
}

/// May closing the window leave the program running in the tray? (Windows/Linux with the tray icon and 'closeToTray' on; macOS always
/// only hides the window, see create_window in lib.rs)
pub fn close_to_tray(core: &Arc<Core>) -> bool {
    cfg!(desktop) && core.set().b("tray") && core.set().b("closeToTray") && lock(&core.platform.tray).built.is_some()
}

/// true if the program builds its own menu bar: always on macOS (which always shows one); PODCASTS_MAC_MENU=1 builds it on other systems
/// too (for testing only)
pub fn mac_menu() -> bool {
    cfg!(desktop) && (cfg!(target_os = "macos") || std::env::var("PODCASTS_MAC_MENU").is_ok_and(|v| v == "1"))
}

/// Progress of all running downloads on the taskbar button (Windows), the Dock icon (macOS) or the launcher (Linux, where supported):
/// share of the received bytes; 'indeterminate' while sizes are unknown; removed when nothing is downloading any more
/// (no-op on Android/iOS, which have no taskbar)
#[cfg(mobile)]
pub fn show_dl_progress(_core: &Arc<Core>) {}
#[cfg(desktop)]
pub fn show_dl_progress(core: &Arc<Core>) {
    let Some(w) = core.app.get_webview_window("main") else { return };
    let (mut rec, mut tot, mut unknown) = (0u64, 0u64, false);
    let n = {
        let a = lock(&core.dl.active);
        for st in a.values() {
            if st.total > 0 {
                rec += st.received;
                tot += st.total;
            } else {
                unknown = true;
            }
        }
        a.len()
    };
    let state = if n == 0 {
        ProgressBarState { status: Some(ProgressBarStatus::None), progress: None }
    } else if tot > 0 {
        ProgressBarState { status: Some(ProgressBarStatus::Normal), progress: Some((rec.min(tot) * 100).checked_div(tot).unwrap_or(0).min(100)) }
    } else {
        ProgressBarState { status: Some(if unknown { ProgressBarStatus::Indeterminate } else { ProgressBarStatus::Normal }), progress: Some(0) }
    };
    let _ = w.set_progress_bar(state);
}

/// While an episode plays or downloads are running, the computer must not go to sleep (the screen may still turn off). Whether an episode
/// plays is reported by the UI ('app:playing'). On Android/iOS this is a no-op (see Platform::awake).
#[cfg(mobile)]
pub fn keep_awake(_core: &Arc<Core>) {}
#[cfg(desktop)]
pub fn keep_awake(core: &Arc<Core>) {
    let need = lock(&core.misc).playing || !lock(&core.dl.active).is_empty() || crate::whisper::busy();
    let mut a = lock(&core.platform.awake);
    if need && a.is_none() {
        *a = keepawake::Builder::default()
            .idle(true)
            .reason("Playing or downloading podcasts")
            .app_name(APP_NAME)
            .app_reverse_domain("com.autevico.mediaverse.podcasts")
            .create()
            .ok();
    } else if !need {
        *a = None; // (dropping it allows sleep again)
    }
}

/// Applies the color scheme of the settings to the window (title bar and system controls): 'light', 'dark' or 'system' - and the font
/// size of the accessibility settings (fontScale, as zoom of the whole page like the zoom of a browser, so that the layout, menus and
/// mouse positions stay consistent; Android cannot zoom the WebView this way: there the UI scales itself, see ui/a11y.js)
pub fn apply_theme(core: &Arc<Core>) {
    let t = match core.set().s("theme").as_str() {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    };
    if let Some(w) = core.app.get_webview_window("main") {
        let _ = w.set_theme(t);
        #[cfg(not(target_os = "android"))]
        {
            let z = core.set().i("fontScale").clamp(80, 200) as f64 / 100.0;
            let _ = w.set_zoom(z);
        }
    }
}

/// Shows a system notification (new episodes, finished downloads, next episode). Returns false if it could not be shown.
pub fn notify(core: &Arc<Core>, title: &str, body: &str) -> bool {
    use tauri_plugin_notification::NotificationExt;
    core.app.notification().builder().title(title).body(body).show().is_ok()
}

/// Takes over the texts and switches of the menu sent by the UI after every language change ('menu:labels'; only strings are taken over)
/// and rebuilds the menu bar (macOS)
pub fn set_menu_labels(core: &Arc<Core>, d: &Value) {
    if !d.is_object() {
        return;
    }
    {
        let mut m = lock(&core.platform.menu);
        for (k, _) in MENU_EN {
            if let Some(v) = d["labels"][k].as_str() {
                m.labels.insert(k.to_string(), v.chars().take(100).collect());
            }
        }
        m.discover_on = d["discoverOn"] != Value::Bool(false);
        m.home_on = d["homeOn"] != Value::Bool(false);
        m.history_on = d["historyOn"] != Value::Bool(false);
        m.stats = d["stats"] != Value::Bool(false);
        m.review = d["review"] == Value::Bool(true);
    }
    if mac_menu() {
        build_menu(core);
    }
    update_tray(core);
}

/// Builds the menu bar (macOS): its texts come from the UI. A click sends 'menu:cmd' with the command name to the UI, which carries it
/// out like the matching button (see the menu event handler in lib.rs).
/// (no-op on Android/iOS: mac_menu() is always false there, so it is never called; it only exists so that the callers compile)
#[cfg(mobile)]
pub fn build_menu(_core: &Arc<Core>) {}
#[cfg(desktop)]
pub fn build_menu(core: &Arc<Core>) {
    let m = lock(&core.platform.menu).clone();
    let app = &core.app;
    let l = |k: &str| m.labels.get(k).cloned().unwrap_or_default();
    let menu = (|| -> tauri::Result<Menu<tauri::Wry>> {
        let item = |id: &str, text: String, acc: Option<&str>| {
            let b = MenuItemBuilder::with_id(id, text);
            match acc {
                Some(a) => b.accelerator(a).build(app),
                None => b.build(app),
            }
        };
        let sep = || PredefinedMenuItem::separator(app);
        let appm = SubmenuBuilder::new(app, "Podcasts")
            .item(&item("about", l("about"), None)?)
            .item(&sep()?)
            .item(&item("settings", l("settings"), Some("CmdOrCtrl+,"))?)
            .item(&sep()?)
            .item(&PredefinedMenuItem::services(app, Some(&l("services")))?)
            .item(&sep()?)
            .item(&PredefinedMenuItem::hide(app, Some(&l("hide")))?)
            .item(&PredefinedMenuItem::hide_others(app, Some(&l("hideOthers")))?)
            .item(&PredefinedMenuItem::show_all(app, Some(&l("showAll")))?)
            .item(&sep()?)
            .item(&PredefinedMenuItem::quit(app, Some(&l("quit")))?)
            .build()?;
        let file = SubmenuBuilder::new(app, l("file"))
            .item(&item("addFeed", l("addFeed"), Some("CmdOrCtrl+N"))?)
            .item(&item("import", l("import"), None)?)
            .item(&item("export", l("export"), None)?)
            .item(&sep()?)
            .item(&item("refresh", l("refresh"), Some("CmdOrCtrl+R"))?)
            .item(&sep()?)
            .item(&PredefinedMenuItem::close_window(app, Some(&l("close")))?)
            .build()?;
        let edit = SubmenuBuilder::new(app, l("edit"))
            .item(&PredefinedMenuItem::undo(app, Some(&l("undo")))?)
            .item(&PredefinedMenuItem::redo(app, Some(&l("redo")))?)
            .item(&sep()?)
            .item(&PredefinedMenuItem::cut(app, Some(&l("cut")))?)
            .item(&PredefinedMenuItem::copy(app, Some(&l("copy")))?)
            .item(&PredefinedMenuItem::paste(app, Some(&l("paste")))?)
            .item(&PredefinedMenuItem::select_all(app, Some(&l("selectAll")))?)
            .build()?;
        let views: Vec<&str> = ["nowplaying", "home", "discover", "shows", "latest", "playlists", "saved", "favorites", "bookmarks", "downloads", "history", "transcripts"]
            .into_iter()
            .filter(|v| (*v != "discover" || m.discover_on) && (*v != "home" || m.home_on) && (*v != "history" || m.history_on))
            .collect();
        let mut view = SubmenuBuilder::new(app, l("view"));
        // (Cmd+1 ... Cmd+9 for the first nine views; there is no key for a tenth)
        for (i, v) in views.iter().enumerate() {
            let acc = format!("CmdOrCtrl+{}", i + 1);
            view = view.item(&item(&format!("nav:{v}"), l(v), (i < 9).then_some(acc.as_str()))?);
        }
        view = view.item(&sep()?).item(&item("search", l("search"), Some("CmdOrCtrl+F"))?);
        if m.stats {
            view = view.item(&item("stats", l("stats"), None)?);
        }
        // (the review of the year only from 15 December to 15 January, see reviewYear in app.js)
        if m.stats && m.review {
            view = view.item(&item("nav:review", l("review"), None)?);
        }
        let view = view.item(&sep()?).item(&PredefinedMenuItem::fullscreen(app, Some(&l("fullscreen")))?).build()?;
        let playback = SubmenuBuilder::new(app, l("playback"))
            .item(&item("playPause", l("playPause"), None)?)
            .item(&item("back", l("back"), Some("CmdOrCtrl+Left"))?)
            .item(&item("fwd", l("fwd"), Some("CmdOrCtrl+Right"))?)
            .build()?;
        let window = SubmenuBuilder::new(app, l("window"))
            .item(&PredefinedMenuItem::minimize(app, Some(&l("minimize")))?)
            .item(&PredefinedMenuItem::maximize(app, Some(&l("zoom")))?)
            .item(&sep()?)
            .item(&item("mini", l("mini"), Some("CmdOrCtrl+Shift+M"))?)
            .item(&sep()?)
            .item(&item("front", l("front"), None)?)
            .build()?;
        let help = SubmenuBuilder::new(app, l("help")).item(&item("help", l("helpItem"), Some("CmdOrCtrl+?"))?).build()?;
        MenuBuilder::new(app).items(&[&appm, &file, &edit, &view, &playback, &window, &help]).build()
    })();
    if let Ok(menu) = menu {
        let _ = app.set_menu(menu);
    }
}

/// Command of a menu click (see build_menu): 'front' brings the window to the front here, everything else goes to the UI
pub fn menu_event(core: &Arc<Core>, id: &str) {
    if id == "front" {
        core.show_window();
    } else if id == "quitApp" {
        // (from the tray menu: quits as Cmd+Q does - the window may only be hidden)
        core.app.exit(0);
    } else {
        // (the mini player needs the window: it is shown first)
        if id == "mini" {
            core.show_window();
        }
        core.emit("menu:cmd", Value::String(id.to_string()));
    }
}

/* ---------- System dialogs ---------- */

/// Waits for the answer of a dialog that reports it through a callback
async fn dialog_result<T>(f: impl FnOnce(tokio::sync::oneshot::Sender<Option<T>>)) -> Option<T> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    f(tx);
    rx.await.ok().flatten()
}

/// File dialog bound to the main window
fn file_dialog(core: &Arc<Core>) -> tauri_plugin_dialog::FileDialogBuilder<tauri::Wry> {
    #[allow(unused_mut)]
    let mut b = core.app.dialog().file();
    // (a parent window exists on the desktop only)
    #[cfg(desktop)]
    if let Some(w) = core.app.get_webview_window("main") {
        b = b.set_parent(&w);
    }
    b
}

/// A temporary file in the program's data folder (for files that come from or go to a content:// address on Android)
fn temp_file(core: &Arc<Core>, name: &str) -> PathBuf {
    let r: u64 = rand::random();
    core.data.join(format!("tmp-{r:016x}-{name}"))
}

/// Lets the user choose a file to open and returns a path to read it from. filter = (name, extensions).
/// On Android the system dialog yields a content:// address, not a path: the file is copied into a temporary file first (which the
/// caller may delete after reading). On Android and iOS no filter is set: the systems only know the types of common file extensions and
/// would grey out the program's own files.
pub async fn pick_file(core: &Arc<Core>, filter: (&str, &[&str])) -> Option<PathBuf> {
    if let Some(dir) = test_dialogs() {
        // (end-to-end tests: the path written in pick.txt, no dialog)
        return std::fs::read_to_string(dir.join("pick.txt")).ok().map(|p| PathBuf::from(p.trim()));
    }
    let b = if cfg!(mobile) { file_dialog(core) } else { file_dialog(core).add_filter(filter.0, filter.1) };
    let p = dialog_result(|tx| b.pick_file(move |p| _ = tx.send(p))).await?;
    match p {
        tauri_plugin_dialog::FilePath::Path(p) => Some(p),
        tauri_plugin_dialog::FilePath::Url(u) if u.scheme() == "file" => u.to_file_path().ok(),
        tauri_plugin_dialog::FilePath::Url(u) => {
            let tmp = temp_file(core, "picked");
            match crate::mobile::copy_file(core, u.as_str(), &tmp.to_string_lossy()).await {
                Ok(()) => Some(tmp),
                Err(e) => {
                    eprintln!("Reading {u}: {e}");
                    None
                }
            }
        }
    }
}

/// End-to-end tests (tests/e2e) cannot operate the file dialogs of the system: with PODCASTS_TEST_DIALOGS = a folder, pick_file and
/// pick_folder return the path written in its file pick.txt and save_bytes writes into that folder, without a dialog. Only read in debug builds, so a
/// release never skips its dialogs.
fn test_dialogs() -> Option<PathBuf> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var_os("PODCASTS_TEST_DIALOGS").map(PathBuf::from).filter(|d| d.is_dir())
}

/// Is `p` a temporary copy made by pick_file? (The caller deletes it after reading.)
pub fn is_temp(core: &Arc<Core>, p: &std::path::Path) -> bool {
    p.parent() == Some(core.data.as_path()) && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("tmp-"))
}

/// Saves `data` in a file chosen by the user. Returns the name of the file, None if the user cancelled.
/// - Desktop: the save dialog of the system.
/// - Android: the dialog yields a content:// address; the data are written to a temporary file and copied there by the native part.
/// - iOS: the save dialog of iOS can only move an existing file, which does not fit; the file goes into the program's 'Documents' folder
///   instead, which the Files app shows ('On My iPhone' > 'Podcasts', see Info.ios.plist), in the subfolder `ios_dir` if given.
pub async fn save_bytes(
    core: &Arc<Core>,
    title: &str,
    dir: Option<PathBuf>,
    name: &str,
    filter: (&str, &[&str]),
    data: Vec<u8>,
    ios_dir: Option<&str>,
) -> anyhow::Result<Option<String>> {
    if let Some(d) = test_dialogs() {
        tokio::fs::write(d.join(name), data).await?;
        return Ok(Some(name.to_string()));
    }
    if cfg!(target_os = "ios") {
        let mut d = core.app.path().document_dir()?;
        if let Some(sub) = ios_dir {
            d = d.join(sub);
        }
        tokio::fs::create_dir_all(&d).await?;
        tokio::fs::write(d.join(name), data).await?;
        return Ok(Some(name.to_string()));
    }
    let mut b = file_dialog(core).add_filter(filter.0, filter.1).set_file_name(name);
    if !title.is_empty() {
        b = b.set_title(title);
    }
    if let Some(d) = dir {
        b = b.set_directory(d);
    }
    let Some(p) = dialog_result(|tx| b.save_file(move |p| _ = tx.send(p))).await else { return Ok(None) };
    let local = match &p {
        tauri_plugin_dialog::FilePath::Path(p) => Some(p.clone()),
        tauri_plugin_dialog::FilePath::Url(u) if u.scheme() == "file" => u.to_file_path().ok(),
        _ => None,
    };
    if let Some(f) = local {
        tokio::fs::write(&f, data).await?;
        return Ok(Some(f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    }
    // (a content:// address of Android)
    let tmp = temp_file(core, name);
    tokio::fs::write(&tmp, data).await?;
    let r = crate::mobile::copy_file(core, &tmp.to_string_lossy(), &p.to_string()).await;
    let _ = tokio::fs::remove_file(&tmp).await;
    r?;
    Ok(Some(name.to_string()))
}

/// Lets the user choose a folder: not possible on Android/iOS (the system offers no folder dialog that yields a file system path), so
/// the downloads stay in the program's own data folder there
#[cfg(mobile)]
pub async fn pick_folder(_core: &Arc<Core>, _title: &str, _start: Option<PathBuf>) -> Option<PathBuf> {
    None
}
/// Lets the user choose a folder (new folders can be created in the dialog)
#[cfg(desktop)]
pub async fn pick_folder(core: &Arc<Core>, title: &str, start: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(dir) = test_dialogs() {
        // (end-to-end tests: the path written in pick.txt)
        return std::fs::read_to_string(dir.join("pick.txt")).ok().map(|p| PathBuf::from(p.trim()));
    }
    let mut b = file_dialog(core).set_can_create_directories(true);
    if !title.is_empty() {
        b = b.set_title(title);
    }
    if let Some(d) = start.filter(|d| d.is_dir()) {
        b = b.set_directory(d);
    }
    dialog_result(|tx| b.pick_folder(move |p| _ = tx.send(p.and_then(|p| p.into_path().ok())))).await
}

/// Opens a folder in the file manager or a web address in the browser
pub fn open_path(core: &Arc<Core>, target: &str) {
    use tauri_plugin_opener::OpenerExt;
    if crate::feeds::is_web(target) {
        let _ = core.app.opener().open_url(target, None::<&str>);
    } else {
        let _ = core.app.opener().open_path(target, None::<&str>);
    }
}
