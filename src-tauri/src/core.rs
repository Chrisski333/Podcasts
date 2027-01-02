//! The central state of the program ([`Core`]): the database, the settings, the HTTP clients, the folders and the state of the running
//! work (downloads, updates, synchronisation, imports). One instance exists for the whole runtime; every module receives it as
//! `&Arc<Core>`.
//!
//! The UI talks to the core only through the single command `call` (see commands.rs) and receives events from it (see [`Core::emit`]).

use crate::db::Db;
use crate::settings::Settings;
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// Name of the program (window title, about window, notifications) and its short name (menus, the program family AUTEVICO Mediaverse)
pub const APP_NAME: &str = "AUTEVICO Mediaverse Podcasts";
pub const SHORT_NAME: &str = "Podcasts";
/// GitHub repository whose releases are checked for a newer version (see update.rs)
pub const UPDATE_REPO: &str = "Chrisski333/Podcasts";

/// Current time in ms since 1970
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Locks a mutex; a mutex poisoned by a panic in another thread is used anyway (its data is still consistent enough for this program)
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// State of the UI-related work that does not belong to a module of its own
#[derive(Default)]
pub struct Misc {
    /// Result of the last check for a new version (see update.rs)
    pub update_info: Option<Value>,
    /// Feeds that were downloaded but could not be read (the last 5, address -> text exactly as received): the 'Add feed' window offers to
    /// save such a feed to a file so that the defect can be analysed
    pub unreadable: VecDeque<(String, String)>,
    /// New episodes for the notification, collected during an update (see updater.rs)
    pub new_eps: Vec<Value>,
    /// Generation of the timer that passes new_eps on (a newer call replaces the timer)
    pub new_eps_gen: u64,
    /// The episode loaded in the player (protected from the download rules) and whether it plays
    pub current_ep: i64,
    pub playing: bool,
    /// Start-up marks of the UI (see 'app:startup')
    pub start_ui: Option<Value>,
}

pub struct Core {
    pub app: AppHandle,
    pub db: Arc<Db>,
    /// Data folder (database, settings, downloads, cover cache)
    pub data: PathBuf,
    /// Default folder of the downloads and folder of the cover cache inside the data folder
    pub dl_default: PathBuf,
    pub art_dir: PathBuf,
    pub settings: Mutex<Settings>,
    /// HTTP client that follows redirects (directories, covers, media, synchronisation)
    pub http: reqwest::Client,
    /// HTTP client that does not follow redirects by itself: feeds are loaded with it so that every redirect and its status code can be seen
    /// (a permanent move of a feed is adopted, see feeds.rs)
    pub http_feed: reqwest::Client,
    /// Identification towards feed and media servers
    pub ua: String,
    pub version: String,
    /// Start of the program (ms since 1970)
    pub started: i64,
    pub misc: Mutex<Misc>,
    /// Data changes not yet reported to the UI (see data_changed) and the generation of the timer that reports them
    changed: Mutex<HashSet<String>>,
    changed_gen: AtomicU64,
    /// Other modules' state
    pub dl: crate::downloads::Downloads,
    pub updater: crate::updater::Updater,
    pub art: crate::media::ArtCache,
    pub opml: Mutex<Option<crate::opml::ImportSession>>,
    pub sync: crate::syncctl::SyncCtl,
    pub platform: crate::platform::Platform,
    pub directory: crate::directory::Directory,
    pub extras: crate::extras::Extras,
    /// Chromecast: found devices and the running cast session (see cast.rs)
    pub cast: crate::cast::Cast,
}

/// Common settings of the HTTP clients: user agent and connection timeout. Certificates: on the desktop the certificate check of the
/// system (rustls-platform-verifier); on Android the built-in root certificates of Mozilla (webpki-root-certs), because the check of the
/// system needs the Java environment of the app there, which the verifier would have to be given at start-up.
fn http_client(ua: &str) -> reqwest::ClientBuilder {
    let b = reqwest::Client::builder().user_agent(ua.to_string()).connect_timeout(Duration::from_secs(20));
    #[cfg(target_os = "android")]
    let b = b.tls_certs_only(webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().filter_map(|c| reqwest::Certificate::from_der(c).ok()));
    b
}

impl Core {
    /// Creates the core: opens the database, loads the settings and builds the HTTP clients
    pub fn new(app: AppHandle, data: PathBuf) -> anyhow::Result<Arc<Core>> {
        std::fs::create_dir_all(&data)?;
        let dl_default = data.join("Downloads");
        let art_dir = data.join("ArtCache");
        std::fs::create_dir_all(&dl_default)?;
        std::fs::create_dir_all(&art_dir)?;
        let version = app.package_info().version.to_string();
        let ua = format!("AUTEVICO-Mediaverse-Podcasts/{version} (+podcast client)");
        let settings = Settings::load(data.join("settings.json"));
        crate::alternates::set_pref(&settings.s("altPref"));
        let db = Db::open(&data.join("podcasts.db"))?;
        let http = http_client(&ua).redirect(reqwest::redirect::Policy::limited(10)).build()?;
        let http_feed = http_client(&ua).redirect(reqwest::redirect::Policy::none()).build()?;
        let core = Arc::new(Core {
            app,
            db,
            data,
            dl_default,
            art_dir,
            settings: Mutex::new(settings),
            http,
            http_feed,
            ua,
            version,
            started: now_ms(),
            misc: Mutex::new(Misc::default()),
            changed: Mutex::new(HashSet::new()),
            changed_gen: AtomicU64::new(0),
            dl: Default::default(),
            updater: Default::default(),
            art: Default::default(),
            opml: Mutex::new(None),
            sync: Default::default(),
            platform: Default::default(),
            directory: crate::directory::Directory::new(),
            extras: Default::default(),
            cast: Default::default(),
        });
        // A random id of this device (for the synchronisation across devices)
        if core.set().s("deviceId").is_empty() {
            let id: [u8; 16] = rand::random();
            core.set_settings(&json!({ "deviceId": hex::encode(id) }), None);
        }
        Ok(core)
    }

    /// The settings (locked)
    pub fn set(&self) -> MutexGuard<'_, Settings> {
        lock(&self.settings)
    }

    /// Changes settings (see Settings::apply), saves them and passes the changed synchronised settings on to the synchronisation.
    /// `ts`: time stamps of values taken over from another device.
    pub fn set_settings(self: &Arc<Self>, p: &Value, ts: Option<&serde_json::Map<String, Value>>) {
        let (changed, sync_was, sync_now) = {
            let mut s = self.set();
            let was = s.b("syncSettings");
            let ch = s.apply(p, ts);
            s.save();
            (ch, was, s.b("syncSettings"))
        };
        // Another preference of the media file (see alternates.rs): work out the file to play of all episodes anew
        if crate::alternates::set_pref(&self.set().s("altPref")) {
            let pref = crate::alternates::pref();
            let me = self.clone();
            tokio::spawn(async move {
                let _ = me.db.write(move |c| crate::alternates::apply(c, pref, "1", &[])).await;
                me.data_changed("episodes");
            });
        }
        // The tray icon on or off (see platform.rs; nothing happens if it stays as it is)
        crate::platform::update_tray(self);
        if !changed.is_empty() || sync_was != sync_now {
            let data = self.set().sync_data();
            self.sync.settings_changed(self, data);
        }
    }

    /// Sends an event to the UI (see the list of events in ui/bridge.js)
    pub fn emit(&self, ch: &str, payload: Value) {
        let _ = self.app.emit(ch, payload);
    }

    /// Tells the UI that data has changed. Several notifications within 250 ms are merged into one so that mass changes (feed update,
    /// OPML import) do not make the UI rebuild constantly. kind = what changed, so that the UI updates only what is affected: 'queue'
    /// (Up next), 'playlists', 'eps' (played/saved/kept), 'dl' (downloads), 'shows' (subscriptions, podcast information), 'feeds'
    /// (updates, import), 'sync' (values of other devices), 'all'
    pub fn data_changed(self: &Arc<Self>, kind: &str) {
        lock(&self.changed).insert(kind.to_string());
        let generation = self.changed_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if me.changed_gen.load(Ordering::SeqCst) != generation {
                return; // a newer change restarted the timer
            }
            let kinds: Vec<String> = lock(&me.changed).drain().collect();
            if kinds.iter().any(|k| k == "queue") {
                crate::downloads::queue_prefetch(&me).await;
            }
            if !kinds.is_empty() {
                crate::mobile::data_changed(&me, &kinds);
                me.emit("data:changed", json!(kinds));
            }
        });
    }

    /// Country code of the system (for country-specific charts and search), e.g. 'de'; 'us' if the system names no region
    pub fn country(&self) -> String {
        sys_locale::get_locale()
            .and_then(|l| l.split(['-', '_']).nth(1).map(|r| r.to_lowercase()))
            .filter(|r| r.len() == 2 && r.bytes().all(|b| b.is_ascii_alphabetic()))
            .unwrap_or_else(|| "us".into())
    }

    /// Name of this computer (for the list of devices of the synchronisation), without '.local'
    pub fn host_name(&self) -> String {
        let h = gethostname::gethostname().to_string_lossy().into_owned();
        h.strip_suffix(".local").unwrap_or(&h).to_string()
    }

    /// Name of the operating system as the UI and the synchronisation know it ('darwin', 'win32', 'linux', 'android', 'ios')
    pub fn platform_name() -> &'static str {
        match std::env::consts::OS {
            "macos" => "darwin",
            "windows" => "win32",
            other => other,
        }
    }

    /// Current download folder: the chosen one if it is usable, otherwise the default folder (determined anew for every download so that
    /// a change takes effect immediately)
    pub fn dl_dir(&self) -> PathBuf {
        let d = self.set().s("downloadDir");
        if !d.is_empty() {
            let p = PathBuf::from(&d);
            if std::fs::create_dir_all(&p).is_ok() && crate::util::writable(&p) {
                return p;
            }
        }
        self.dl_default.clone()
    }

    /// Settings that are passed on to the UI (including the system languages for the automatic language, and the program version)
    pub fn public_settings(self: &Arc<Self>) -> Value {
        let s = self.set();
        let g = |k: &str| s.get(k).clone();
        let accent = if s.b("accentChosen") { g("accent") } else { json!("petrol") };
        let mut langs: Vec<String> = sys_locale::get_locales().collect();
        if langs.is_empty() {
            langs.push("en-US".into());
        }
        let dl_now = if s.s("downloadDir").is_empty() { self.dl_default.to_string_lossy().into_owned() } else { s.s("downloadDir") };
        let mut out = json!({
            "lang": g("lang"), "theme": g("theme"), "accent": accent, "country": self.country(), "dlParallel": g("dlParallel"),
            "downloadDir": g("downloadDir"), "dlDirNow": dl_now, "stats": g("stats"), "skipBack": g("skipBack"), "skipFwd": g("skipFwd"),
            "interval": g("interval"), "onStart": g("onStart"), "autoDeleteDl": g("autoDeleteDl"), "discoverOn": g("discoverOn"),
            "latestRange": g("latestRange"), "confirmUnsub": g("confirmUnsub"), "notifyNew": g("notifyNew"), "notifyDl": g("notifyDl"),
            "notifyNext": g("notifyNext"), "syncDir": g("syncDir"), "syncSettings": g("syncSettings"), "updateCheck": g("updateCheck"), "updateAuto": g("updateAuto"), "canUpdate": crate::update::can_install(),
            "homeOn": g("homeOn"), "recExternal": g("recExternal"), "podroll": g("podroll"), "autoToc": g("autoToc"), "queueMax": g("queueMax"), "queueDl": g("queueDl"), "eq": g("eq"), "eqBands": g("eqBands"), "tray": g("tray"), "closeToTray": g("closeToTray"), "startView": g("startView"), "autoDeleteDays": g("autoDeleteDays"),
            "dlKeepN": g("dlKeepN"), "dlMaxGB": g("dlMaxGB"), "dlNoMetered": g("dlNoMetered"), "dlTimeOn": g("dlTimeOn"),
            "dlFrom": g("dlFrom"), "dlTo": g("dlTo"), "dirSource": g("dirSource"), "piAvailable": crate::directory::pi_available(),
            "historyOn": g("historyOn"), "reviewHide": g("reviewHide"), "trIndex": g("trIndex"),
            "audioLevel": g("audioLevel"), "voiceBoost": g("voiceBoost"), "sleepFade": g("sleepFade"), "autoRewind": g("autoRewind"), "podping": g("podping"), "sleepShake": g("sleepShake"),
            "autoBackup": g("autoBackup"), "keys": g("keys"),
            "qDlOn": g("qDlOn"), "qDlN": g("qDlN"), "qDlWifi": g("qDlWifi"), "autoSleep": g("autoSleep"), "autoSleepFrom": g("autoSleepFrom"),
            "autoSleepTo": g("autoSleepTo"), "sleepLast": g("sleepLast"), "subSize": g("subSize"), "subPos": g("subPos"),
            "altPref": g("altPref"), "trModel": g("trModel"), "trLang": g("trLang"), "trAuto": g("trAuto"),
            "fontScale": g("fontScale"), "a11yFocus": g("a11yFocus"), "a11yContrast": g("a11yContrast"), "a11yIcons": g("a11yIcons"),
            "a11yMotion": g("a11yMotion"), "toastLong": g("toastLong"),
            "gpService": g("gpService"), "gpServer": g("gpServer"), "gpUser": g("gpUser"), "gpHasPass": !s.s("gpPass").is_empty(),
            "wpUrl": g("wpUrl"), "wpUser": g("wpUser"),
            "systemLangs": langs, "version": self.version,
        });
        drop(s);
        out["wpOn"] = json!(self.sync.wp_configured(self));
        out
    }

    /// Remembers a feed that could not be read (see Misc::unreadable)
    pub fn remember_unreadable(&self, url: &str, text: &str) {
        let mut m = lock(&self.misc);
        m.unreadable.retain(|(u, _)| u != url);
        m.unreadable.push_back((url.to_string(), text.to_string()));
        while m.unreadable.len() > 5 {
            m.unreadable.pop_front();
        }
    }

    /// Brings the main window to the front
    pub fn show_window(&self) {
        if let Some(w) = self.app.get_webview_window("main") {
            // (restoring a minimised window exists on the desktop only)
            #[cfg(desktop)]
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
    }
}
