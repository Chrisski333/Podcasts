//! Synchronisation across devices through a folder that a sync service (iCloud Drive, OneDrive, Dropbox, Google Drive, Nextcloud,
//! Syncthing, ...) keeps the same on all devices - no own server needed - or through a WordPress website with the plugin 'AUTEVICO
//! Mediaverse Podcasts Sync' (see wpsync.rs: the same files, end-to-end encrypted). The two ways can run side by side, each with its own
//! [`Engine`]. Only the storage differs ([`Store`]: a folder or the WordPress website):
//!   write(gz) the own file · list() the files of the other devices with a key that changes with their content · read(name) one of them ·
//!   timing() the rounds · state 'active' or (WordPress) 'pending' / 'password' / 'removed' / 'forbidden' · check() asks for the state
//!
//! How it works:
//!   - Every device writes only its own file '<device id>.json.gz' and reads the files of the other devices. As no two devices ever write
//!     the same file, the sync services never produce conflict copies. The database itself is never put into the folder (a database file
//!     copied by a sync service while it is written would be damaged).
//!   - Synchronised: subscriptions, 'download automatically' and 'notify' per podcast, playback position (with the time of the last
//!     playback), played, saved, the queue 'Up next' and the playlists; optionally (if switched on in the settings) the settings of the
//!     program that do not belong to a device (see settings::SYNCED). Not synchronised: downloads, covers, folders and other device settings.
//!   - Every value has the time stamp of its last change (columns *_ts, set by the triggers in db.rs). Merging takes the newer value per
//!     field ('last change wins'); a value taken over keeps the time stamp of the device it came from, so it is not sent back as a change.
//!     The queue is synchronised as a whole (the newest queue wins). Playlists are recognised by their uid; per playlist the newest version
//!     wins as a whole (name and episodes or rules, time = updated_at); a deleted playlist (playlist_gone) is deleted on the other devices unless it
//!     was changed there after the deletion.
//!   - Podcasts and episodes are recognised by the feed address (normalised, see feeds::norm_url) and the guid of the episode; podcasts that
//!     are subscribed on another device are subscribed here (the feed is loaded), episodes that are not known here yet are fetched by
//!     updating their podcast (at most once an hour per podcast).
//!   - The own file is written 10 seconds after a change (while playing at most every 2 minutes) and only if its content changed; the files
//!     of the other devices are read when the folder reports a change and at least every minute (only files whose size or time changed are
//!     read again). Files are written to a temporary file first and then renamed, so the other devices never read half a file.
//!   - iCloud on macOS may keep files of other devices only in the cloud (shown as '.<name>.icloud'); they are requested with 'brctl
//!     download'.
//!
//! File format (JSON, gzip): { format: 1, app, version, device: { id, name, platform }, written,
//!   shows: [[feed_url, title, author, subscribed, sub_ts, auto_download, auto_ts, notify, notify_ts, auto_queue, aq_ts, groups, groups_ts]],
//!   eps:   [[show index, guid, position, pos_ts, last_played, played, played_ts, saved, saved_at, saved_ts, cont_hide, rating, rating_ts,
//!            note, note_ts, my_chapters, my_ch_ts]],
//!   (auto_queue/aq_ts and rating/rating_ts since 3.4.0, groups (array of names)/groups_ts and note/note_ts since 3.4.1, my_chapters (own
//!   chapters as JSON text, see mychapters.rs)/my_ch_ts since 3.5.5; older versions ignore them, and their files lack them: read as 0 / empty)
//!   queue: { ts, items: [[show index, guid]] },
//!   playlists: [[uid, name, ts, [[show index, guid]], rules]], plGone: [[uid, ts]] (rules: of a smart playlist, since 3.3.3, else null),
//!   marks: [[uid, show index, guid, at, note, ts, deleted]] (bookmarks, since 3.1.0; older versions ignore them),
//!   settings: { values: { key: value }, ts: { key: ms } } (only if the device synchronises its settings) }

use crate::core::{Core, lock, now_ms};
use crate::db::{exec, i, meta, one, rows, s, set_meta, tx};
use crate::feeds::norm_url;
use crate::wpsync::{WpError, WpStore};
use anyhow::{Result, anyhow};
use flate2::Compression;
use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const FORMAT: i64 = 1;
const EXPORT_DELAY: i64 = 10_000;
const EXPORT_MAX_WAIT: i64 = 120_000;
const IMPORT_POLL: i64 = 60_000;
const TICK: Duration = Duration::from_secs(5);
/// A podcast is updated for the sync (to find episodes that are not known here yet) at most once an hour; a feed that could not be loaded
/// for subscribing is tried again after an hour
const REFRESH_GAP: i64 = 3_600_000;
const LOAD_RETRY: i64 = 3_600_000;

/// Is `n` the file name of another device ('<32 hex digits>.json.gz')?
fn is_sync_file(n: &str) -> bool {
    n.strip_suffix(".json.gz").is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
}

/// Times of the rounds of a store
struct Timing {
    export_delay: i64,
    max_wait: i64,
    poll: i64,
    min_gap: i64,
}

/// Storage of the files in a folder; the key of a file is its time and size
pub struct FolderStore {
    dir: PathBuf,
    own: String,
    device_id: String,
}

impl FolderStore {
    async fn write(&self, gz: &[u8]) -> Result<()> {
        tokio::fs::create_dir_all(&self.dir).await?;
        let tmp = self.dir.join(format!(".{}.tmp", self.device_id));
        let file = self.dir.join(&self.own);
        tokio::fs::write(&tmp, gz).await?;
        // (on Windows a sync service may hold the old file for a moment - then it is overwritten directly)
        if tokio::fs::rename(&tmp, &file).await.is_err() {
            tokio::fs::write(&file, gz).await?;
            let _ = tokio::fs::remove_file(&tmp).await;
        }
        Ok(())
    }

    async fn list(&self) -> Result<Vec<(String, String)>> {
        let mut rd = tokio::fs::read_dir(&self.dir).await?;
        let mut out = vec![];
        while let Some(e) = rd.next_entry().await? {
            let n = e.file_name().to_string_lossy().into_owned();
            // iCloud (macOS): files that are only in the cloud are requested; they are read on one of the next rounds
            if cfg!(target_os = "macos")
                && let Some(real) = n.strip_prefix('.').and_then(|x| x.strip_suffix(".icloud"))
                && is_sync_file(real)
                && real != self.own
            {
                let _ = tokio::process::Command::new("brctl").arg("download").arg(self.dir.join(real)).spawn();
            }
            if !is_sync_file(&n) || n == self.own {
                continue;
            }
            if let Ok(m) = e.metadata().await {
                let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis()).unwrap_or(0);
                out.push((n, format!("{t}:{}", m.len())));
            }
        }
        Ok(out)
    }
}

/// Storage of an engine: a folder or the WordPress website
pub enum Store {
    Folder(FolderStore),
    Wp(Box<WpStore>),
}

/// An error of a WordPress store as anyhow error (its code is kept, see err_code)
fn wp(e: WpError) -> anyhow::Error {
    anyhow::Error::new(e)
}

/// Code of an error for the UI: the code of a WordPress error, the kind of a file system error, otherwise the message
fn err_code(e: &anyhow::Error) -> String {
    if let Some(w) = e.downcast_ref::<WpError>() {
        return w.code.clone();
    }
    if let Some(io) = e.downcast_ref::<std::io::Error>() {
        return match io.kind() {
            std::io::ErrorKind::NotFound => "ENOENT".into(),
            std::io::ErrorKind::PermissionDenied => "EACCES".into(),
            _ => io.to_string(),
        };
    }
    e.to_string()
}

impl Store {
    fn kind(&self) -> &'static str {
        match self {
            Store::Folder(_) => "folder",
            Store::Wp(_) => "wp",
        }
    }
    fn state(&self) -> String {
        match self {
            Store::Folder(_) => "active".into(),
            Store::Wp(w) => w.state.clone(),
        }
    }
    fn exists(&self) -> bool {
        match self {
            Store::Folder(f) => f.dir.join(&f.own).exists(),
            Store::Wp(w) => w.written,
        }
    }
    fn timing(&self) -> Timing {
        match self {
            Store::Folder(_) => Timing { export_delay: EXPORT_DELAY, max_wait: EXPORT_MAX_WAIT, poll: IMPORT_POLL, min_gap: 0 },
            // the other devices are read every 'interval' minutes, the own data written at most that often (10 s after a change)
            Store::Wp(w) => {
                let p = w.interval.max(1) * 60_000;
                Timing { export_delay: 10_000, max_wait: p, poll: p, min_gap: p }
            }
        }
    }
    async fn write(&mut self, gz: &[u8]) -> Result<()> {
        match self {
            Store::Folder(f) => f.write(gz).await,
            Store::Wp(w) => w.write(gz).await.map_err(wp),
        }
    }
    async fn list(&mut self) -> Result<Vec<(String, String)>> {
        match self {
            Store::Folder(f) => f.list().await,
            Store::Wp(w) => w.list().await.map_err(wp),
        }
    }
    async fn read(&mut self, name: &str) -> Result<Vec<u8>> {
        match self {
            Store::Folder(f) => Ok(tokio::fs::read(f.dir.join(name)).await?),
            Store::Wp(w) => w.read(name).await.map_err(wp),
        }
    }
    async fn check(&mut self) -> Result<()> {
        match self {
            Store::Folder(_) => Ok(()),
            Store::Wp(w) => w.check().await.map_err(wp),
        }
    }
}

/// Configuration of an engine
pub struct Cfg {
    pub device_id: String,
    pub device_name: String,
    pub version: String,
    /// Synchronised settings { values, ts } (None = the settings are not synchronised)
    pub settings: Option<Value>,
    /// Additional fields of the state (WordPress: base, user)
    pub info: Value,
}

/// State of an engine that only the running step uses
#[derive(Default)]
struct Inner {
    cfg: Option<Cfg>,
    store: Option<Store>,
    /// Time the state of a store that is not active was last asked for
    state_at: i64,
    /// The synchronised settings changed since the own file was written
    settings_changed: bool,
    last_hash: Option<String>,
    last_export_dirty: i64,
    last_export_at: i64,
    last_import_poll: i64,
    force_apply: bool,
    /// File name -> (key, document) of the other devices
    files: HashMap<String, (String, Value)>,
    /// Show id -> time it was updated for the sync
    refreshed_at: HashMap<i64, i64>,
    /// Feed address -> time loading it failed
    load_failed: HashMap<String, i64>,
    /// Normalised feed address of another device -> local show id, for podcasts that exist here under another address (the feed moved, or
    /// loading it found the same podcast already subscribed under another address)
    aliases: HashMap<String, i64>,
}

/// One synchronisation (folder or WordPress)
pub struct Engine {
    /// Event of the state for the UI: 'sync:status' or 'wp:status'
    event: &'static str,
    /// All steps run one after another (never two at the same time)
    inner: tokio::sync::Mutex<Inner>,
    status: Mutex<Value>,
    /// Generation of the configuration: the timer and the folder watcher of an older configuration stop
    generation: AtomicU64,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    /// Generation of the debounce timer of the folder watcher
    watch_gen: Arc<AtomicU64>,
}

impl Engine {
    pub fn new(event: &'static str) -> Engine {
        Engine {
            event,
            inner: Default::default(),
            status: Mutex::new(json!({ "on": false })),
            generation: AtomicU64::new(0),
            watcher: Mutex::new(None),
            watch_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn status(&self) -> Value {
        lock(&self.status).clone()
    }

    fn set_status(&self, core: &Arc<Core>, p: Value) {
        let st = {
            let mut s = lock(&self.status);
            if let (Some(m), Some(pm)) = (s.as_object_mut(), p.as_object()) {
                for (k, v) in pm {
                    m.insert(k.clone(), v.clone());
                }
            }
            s.clone()
        };
        core.sync.status_changed(core, self.event, &st);
    }

    /// Error of a step: shown in the state (a WordPress error may also change the state of the store, e.g. 'removed')
    fn fail(&self, core: &Arc<Core>, inner: &Inner, e: anyhow::Error) {
        let mut p = json!({ "error": err_code(&e) });
        if let Some(st) = &inner.store {
            p["state"] = json!(st.state());
        }
        self.set_status(core, p);
    }

    /// Switches the synchronisation on (cfg and store) or off (None)
    pub async fn configure(self: &Arc<Self>, core: &Arc<Core>, setup: Option<(Cfg, Store)>) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *lock(&self.watcher) = None;
        let mut g = self.inner.lock().await;
        *g = Inner { last_export_dirty: -1, ..Default::default() };
        let Some((cfg, store)) = setup else {
            *lock(&self.status) = json!({ "on": false });
            core.sync.status_changed(core, self.event, &json!({ "on": false }));
            return;
        };
        let mut st = json!({ "on": true, "kind": store.kind(), "dir": "", "state": store.state(), "at": 0, "error": null, "devices": [] });
        if let Store::Folder(f) = &store {
            st["dir"] = json!(f.dir.to_string_lossy());
        }
        if let Some(m) = cfg.info.as_object() {
            for (k, v) in m {
                st[k] = v.clone();
            }
        }
        *lock(&self.status) = st.clone();
        core.sync.status_changed(core, self.event, &st);
        let folder = if let Store::Folder(f) = &store { Some(f.dir.clone()) } else { None };
        let active = store.state() == "active";
        g.cfg = Some(cfg);
        g.store = Some(store);
        if let Some(dir) = folder {
            match std::fs::create_dir_all(&dir).map_err(anyhow::Error::from).and_then(|_| self.watch(core, &dir)) {
                Ok(w) => *lock(&self.watcher) = Some(w),
                Err(e) => self.set_status(core, json!({ "error": err_code(&e) })),
            }
            if let Err(e) = self.import_now(core, &mut g).await.and(self.export_now(core, &mut g).await) {
                self.fail(core, &g, e);
            }
        }
        drop(g);
        // the rounds (see tick)
        let me = self.clone();
        let core2 = core.clone();
        tauri::async_runtime::spawn(async move {
            if !active {
                me.tick(&core2).await;
            }
            loop {
                tokio::time::sleep(TICK).await;
                if me.generation.load(Ordering::SeqCst) != generation {
                    break;
                }
                me.tick(&core2).await;
            }
        });
    }

    /// Watches the folder: a change reads the files of the other devices 2 seconds later (several changes in a row only once)
    fn watch(self: &Arc<Self>, core: &Arc<Core>, dir: &std::path::Path) -> Result<notify::RecommendedWatcher> {
        use notify::Watcher;
        let (me, core) = (self.clone(), core.clone());
        let wg = self.watch_gen.clone();
        let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if res.is_err() {
                return;
            }
            let g = wg.fetch_add(1, Ordering::SeqCst) + 1;
            let (me, core, wg) = (me.clone(), core.clone(), wg.clone());
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                if wg.load(Ordering::SeqCst) == g {
                    let mut inner = me.inner.lock().await;
                    if inner.cfg.is_some()
                        && let Err(e) = me.import_now(&core, &mut inner).await
                    {
                        me.fail(&core, &inner, e);
                    }
                }
            });
        })?;
        w.watch(dir, notify::RecursiveMode::NonRecursive)?;
        Ok(w)
    }

    /// A round: writes the own file when it is due and reads the files of the other devices when it is due. A store that is not active
    /// (WordPress: waiting for the registration code, new password, removed) is only asked for its state - while waiting for the code every 5
    /// seconds, otherwise every minute; once it is active, the synchronisation begins.
    async fn tick(&self, core: &Arc<Core>) {
        let mut g = self.inner.lock().await;
        if g.cfg.is_none() {
            return;
        }
        let now = now_ms();
        let state = g.store.as_ref().map(Store::state).unwrap_or_default();
        if state != "active" {
            let wait = if state == "pending" || state == "unknown" { 5_000 } else { 60_000 };
            if now - g.state_at < wait {
                return;
            }
            g.state_at = now;
            let r = g.store.as_mut().unwrap().check().await;
            match r {
                Ok(()) => {
                    let (st, interval, expires) = match g.store.as_ref() {
                        Some(Store::Wp(w)) => (w.state.clone(), w.interval, w.expires),
                        _ => ("active".into(), 0, 0),
                    };
                    self.set_status(core, json!({ "state": st, "interval": interval, "expires": expires, "error": null }));
                    if st == "active" {
                        g.last_import_poll = 0;
                        g.last_hash = None;
                        g.force_apply = true;
                        if let Err(e) = self.import_now(core, &mut g).await.and(self.export_now(core, &mut g).await) {
                            self.fail(core, &g, e);
                        }
                    }
                }
                Err(e) => self.fail(core, &g, e),
            }
            return;
        }
        let t = g.store.as_ref().unwrap().timing();
        let dirty = core.db.read(|c| meta(c, "dirty")).await.unwrap_or(0);
        if (g.settings_changed || (dirty > g.last_export_dirty && (now - dirty >= t.export_delay || now - g.last_export_at >= t.max_wait)))
            && now - g.last_export_at >= t.min_gap
            && let Err(e) = self.export_now(core, &mut g).await
        {
            self.fail(core, &g, e);
        }
        if now - g.last_import_poll >= t.poll
            && let Err(e) = self.import_now(core, &mut g).await
        {
            self.fail(core, &g, e);
        }
    }

    /* ---------- Writing the own file ---------- */

    async fn export_now(&self, core: &Arc<Core>, g: &mut Inner) -> Result<()> {
        let Some(cfg) = &g.cfg else { return Ok(()) };
        let settings = cfg.settings.clone();
        let (dirty, mut data) = core.db.read(|c| Ok((meta(c, "dirty")?, snapshot(c)?))).await?;
        if let Some(st) = settings {
            data["settings"] = st;
        }
        let body = data.to_string();
        let hash = hex::encode(Sha1::digest(body.as_bytes()));
        g.last_export_dirty = dirty;
        g.last_export_at = now_ms();
        g.settings_changed = false;
        let store = g.store.as_mut().ok_or_else(|| anyhow!("off"))?;
        if g.last_hash.as_deref() == Some(&hash) && store.exists() {
            return Ok(());
        }
        let cfg = g.cfg.as_ref().unwrap();
        let mut doc = json!({
            "format": FORMAT, "app": "AUTEVICO Mediaverse Podcasts", "version": cfg.version,
            "device": { "id": cfg.device_id, "name": cfg.device_name, "platform": Core::platform_name() }, "written": now_ms(),
        });
        if let (Some(d), Some(m)) = (doc.as_object_mut(), data.as_object()) {
            for (k, v) in m {
                d.insert(k.clone(), v.clone());
            }
        }
        let gz = gzip(doc.to_string().as_bytes())?;
        store.write(&gz).await?;
        g.last_hash = Some(hash);
        self.set_status(core, json!({ "at": now_ms(), "error": null }));
        Ok(())
    }

    /* ---------- Reading the files of the other devices ---------- */

    async fn read_others(&self, core: &Arc<Core>, g: &mut Inner) -> Result<bool> {
        let store = g.store.as_mut().ok_or_else(|| anyhow!("off"))?;
        let mut changed = false;
        let mut present = HashSet::new();
        for (n, key) in store.list().await? {
            present.insert(n.clone());
            if g.files.get(&n).is_some_and(|(k, _)| *k == key) {
                continue;
            }
            match store.read(&n).await {
                Ok(buf) => {
                    if let Some(doc) = gunzip(&buf).ok().and_then(|t| serde_json::from_slice::<Value>(&t).ok())
                        && doc["format"] == FORMAT
                        && doc["shows"].is_array()
                        && doc["eps"].is_array()
                    {
                        g.files.insert(n, (key, doc));
                        changed = true;
                    }
                }
                // still being written or downloaded by the sync service: read again next time. (WordPress: data that cannot be decrypted -
                // another password - is skipped; the device sends it again once it knows the new password.)
                Err(e) => {
                    if e.downcast_ref::<WpError>().is_some_and(|w| ["unknown_device", "password", "forbidden", "pending"].contains(&w.code.as_str())) {
                        return Err(e);
                    }
                }
            }
        }
        g.files.retain(|n, _| present.contains(n));
        let mut devices: Vec<Value> = g
            .files
            .values()
            .map(|(_, d)| {
                json!({ "name": d["device"]["name"].as_str().unwrap_or("?").chars().take(100).collect::<String>(), "platform": d["device"]["platform"],
                    "written": d["written"].as_i64().unwrap_or(0), "version": d["version"].as_str().unwrap_or("") })
            })
            .collect();
        devices.sort_by_key(|d| -d["written"].as_i64().unwrap_or(0));
        self.set_status(core, json!({ "devices": devices }));
        Ok(changed)
    }

    async fn import_now(&self, core: &Arc<Core>, g: &mut Inner) -> Result<()> {
        if g.cfg.is_none() {
            return Ok(());
        }
        g.last_import_poll = now_ms();
        let changed = self.read_others(core, g).await?;
        if !changed && !g.force_apply {
            self.set_status(core, json!({ "at": now_ms(), "error": null }));
            return Ok(());
        }
        g.force_apply = false;
        let docs: Arc<Vec<Value>> = Arc::new(g.files.values().map(|(_, d)| d.clone()).collect());
        let loaded = load_missing(core, g, &docs).await;
        let aliases = Arc::new(g.aliases.clone());
        let mut r = merge(core, docs.clone(), aliases.clone()).await?;
        // Episodes that another device knows but this one not yet: update their podcasts once and merge again
        let now = now_ms();
        let to_refresh: Vec<i64> = r.missing.iter().copied().filter(|id| now - g.refreshed_at.get(id).copied().unwrap_or(0) >= REFRESH_GAP).collect();
        if !to_refresh.is_empty() {
            for id in to_refresh {
                g.refreshed_at.insert(id, now_ms());
                let _ = crate::feeds::refresh_show(core, id, false).await;
            }
            let r2 = merge(core, docs.clone(), aliases).await?;
            r.eps.extend(r2.eps);
            r.played.extend(r2.played.into_iter().filter(|p| !r.played.contains(p)).collect::<Vec<_>>());
            r.changed |= r2.changed;
        }
        if r.changed || loaded > 0 {
            core.sync.applied(core, r.eps.into_iter().collect(), r.played).await;
        }
        merge_settings(core, g, &docs);
        self.set_status(core, json!({ "at": now_ms(), "error": null }));
        Ok(())
    }

    /* ---------- Control from outside ---------- */

    /// Merge and write right away ('Synchronise now'); returns the state
    pub async fn now(&self, core: &Arc<Core>) -> Value {
        let mut g = self.inner.lock().await;
        if g.store.as_ref().is_some_and(|s| s.state() != "active") {
            match g.store.as_mut().unwrap().check().await {
                Ok(()) => {
                    let st = g.store.as_ref().unwrap().state();
                    self.set_status(core, json!({ "state": st }));
                }
                Err(e) => self.fail(core, &g, e),
            }
        }
        if g.store.as_ref().is_some_and(|s| s.state() == "active") {
            g.force_apply = true;
            if let Err(e) = self.import_now(core, &mut g).await.and(self.export_now(core, &mut g).await) {
                self.fail(core, &g, e);
            }
        }
        drop(g);
        self.status()
    }

    /// New values of the synchronised settings ({ values, ts }, or None = the settings are not synchronised); written with the next round
    /// (switched on: the settings of the other devices are merged with the next round, even if their files did not change)
    pub async fn set_settings(&self, data: Option<Value>) {
        let mut g = self.inner.lock().await;
        let Some(cfg) = g.cfg.as_mut() else { return };
        let was = cfg.settings.is_some();
        cfg.settings = data;
        if cfg.settings.is_some() && !was {
            g.force_apply = true;
        }
        g.settings_changed = true;
    }

    /// Writes the own file now (before quitting)
    pub async fn flush(&self, core: &Arc<Core>) {
        let mut g = self.inner.lock().await;
        if g.store.as_ref().is_some_and(|s| s.state() == "active")
            && let Err(e) = self.export_now(core, &mut g).await
        {
            self.fail(core, &g, e);
        }
    }

    /// After a full update new episodes may be known: merge again
    pub async fn after_refresh(&self, core: &Arc<Core>) {
        let mut g = self.inner.lock().await;
        if g.cfg.is_none() {
            return;
        }
        g.force_apply = true;
        if g.store.as_ref().is_some_and(|s| s.state() == "active")
            && let Err(e) = self.import_now(core, &mut g).await
        {
            self.fail(core, &g, e);
        }
    }

    /// Runs `f` with the WordPress store of this engine (None if it has none): new password, leaving
    pub async fn with_wp<T>(&self, f: impl AsyncFnOnce(&mut WpStore) -> T) -> Option<T> {
        let mut g = self.inner.lock().await;
        match g.store.as_mut() {
            Some(Store::Wp(w)) => Some(f(w).await),
            _ => None,
        }
    }
}

/* ---------- Helpers ---------- */

fn gzip(data: &[u8]) -> Result<Vec<u8>> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), Compression::default());
    e.write_all(data)?;
    Ok(e.finish()?)
}

fn gunzip(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(data).take(256 * 1024 * 1024).read_to_end(&mut out)?;
    Ok(out)
}

/// Integer of a JSON value (numbers sent as floating point are rounded down; anything else is 0)
fn n(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).unwrap_or(0)
}
/// A guid as text (numbers are converted)
fn guid_of(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Null => String::new(),
        o => o.to_string(),
    }
}

/// The own data for the file (see the top of this file; without the header fields)
pub fn snapshot(c: &Connection) -> Result<Value> {
    let shows = rows(
        c,
        "SELECT id, feed_url, title, author, subscribed, sub_ts, auto_download, auto_ts, notify, notify_ts, auto_queue, aq_ts, groups, groups_ts FROM shows
         WHERE feed_url NOT LIKE 'local:%' AND (sub_ts > 0 OR auto_ts > 0 OR notify_ts > 0 OR aq_ts > 0 OR groups_ts > 0
           OR id IN (SELECT show_id FROM episodes WHERE pos_ts > 0 OR played_ts > 0 OR saved_ts > 0 OR cont_hide > 0 OR rating_ts > 0 OR note_ts > 0 OR my_ch_ts > 0)
           OR id IN (SELECT e.show_id FROM queue q JOIN episodes e ON e.id = q.episode_id)
           OR id IN (SELECT e.show_id FROM playlist_items i JOIN episodes e ON e.id = i.episode_id)
           OR id IN (SELECT e.show_id FROM bookmarks b JOIN episodes e ON e.id = b.episode_id)) ORDER BY id",
        [],
    )?;
    let idx: HashMap<i64, usize> = shows.iter().enumerate().map(|(k, x)| (i(x, "id"), k)).collect();
    let ix = |r: &Value| idx.get(&i(r, "show_id")).copied();
    let eps: Vec<Value> = rows(
        c,
        "SELECT show_id, guid, position, pos_ts, last_played, played, played_ts, saved, saved_at, saved_ts, cont_hide, rating, rating_ts, note, note_ts,
                my_chapters, my_ch_ts FROM episodes
         WHERE pos_ts > 0 OR played_ts > 0 OR saved_ts > 0 OR cont_hide > 0 OR rating_ts > 0 OR note_ts > 0 OR my_ch_ts > 0",
        [],
    )?
    .iter()
    .filter_map(|e| {
        Some(json!([ix(e)?, s(e, "guid"), e["position"].as_f64().unwrap_or(0.0).round() as i64, i(e, "pos_ts"), i(e, "last_played"), i(e, "played"),
            i(e, "played_ts"), i(e, "saved"), i(e, "saved_at"), i(e, "saved_ts"), i(e, "cont_hide"), i(e, "rating"), i(e, "rating_ts"),
            s(e, "note"), i(e, "note_ts"), s(e, "my_chapters"), i(e, "my_ch_ts")]))
    })
    .collect();
    let items: Vec<Value> =
        rows(c, "SELECT e.show_id, e.guid FROM queue q JOIN episodes e ON e.id = q.episode_id ORDER BY q.ord", [])?.iter().filter_map(|r| Some(json!([ix(r)?, s(r, "guid")]))).collect();
    let mut playlists = vec![];
    for p in rows(c, "SELECT id, uid, name, updated_at, rules FROM playlists WHERE uid IS NOT NULL ORDER BY id", [])? {
        let its: Vec<Value> = rows(c, "SELECT e.show_id, e.guid FROM playlist_items i JOIN episodes e ON e.id = i.episode_id WHERE i.playlist_id=? ORDER BY i.ord", [i(&p, "id")])?
            .iter()
            .filter_map(|r| Some(json!([ix(r)?, s(r, "guid")])))
            .collect();
        // (5th element: the rules of a smart playlist, null for an ordinary one - older versions ignore it)
        let rules = p["rules"].as_str().and_then(|t| serde_json::from_str::<Value>(t).ok()).and_then(|v| crate::smartlist::clean(&v)).unwrap_or(Value::Null);
        playlists.push(json!([s(&p, "uid"), s(&p, "name"), i(&p, "updated_at"), its, rules]));
    }
    let gone: Vec<Value> = rows(c, "SELECT uid, ts FROM playlist_gone", [])?.iter().map(|g| json!([s(g, "uid"), i(g, "ts")])).collect();
    let marks = crate::bookmarks::snapshot(c, &|sid| idx.get(&sid).copied())?;
    let shows: Vec<Value> = shows
        .iter()
        .map(|x| {
            json!([s(x, "feed_url"), s(x, "title"), s(x, "author"), i(x, "subscribed"), i(x, "sub_ts"), i(x, "auto_download"), i(x, "auto_ts"),
                i(x, "notify"), i(x, "notify_ts"), i(x, "auto_queue"), i(x, "aq_ts"), crate::groups::parse(s(x, "groups")), i(x, "groups_ts")])
        })
        .collect();
    Ok(json!({ "shows": shows, "eps": eps, "queue": { "ts": meta(c, "queue_ts")?, "items": items }, "playlists": playlists, "plGone": gone,
        "marks": marks }))
}

/// Local show per normalised feed address (a subscribed one is preferred), plus the aliases
fn show_map(c: &Connection, aliases: &HashMap<String, i64>) -> Result<HashMap<String, i64>> {
    let mut m: HashMap<String, (i64, bool)> = HashMap::new();
    for x in rows(c, "SELECT id, feed_url, subscribed FROM shows", [])? {
        let k = norm_url(s(&x, "feed_url"));
        let sub = i(&x, "subscribed") == 1;
        if m.get(&k).is_none_or(|o| sub && !o.1) {
            m.insert(k, (i(&x, "id"), sub));
        }
    }
    let mut out: HashMap<String, i64> = m.into_iter().map(|(k, v)| (k, v.0)).collect();
    for (k, id) in aliases {
        out.entry(k.clone()).or_insert(*id);
    }
    Ok(out)
}

/// Loads the podcasts that another device subscribed (newer than here) or that hold saved episodes / queue entries / playlist entries, but
/// do not exist here. Returns the number of loaded podcasts.
async fn load_missing(core: &Arc<Core>, g: &mut Inner, docs: &[Value]) -> usize {
    let aliases = g.aliases.clone();
    let Ok(local) = core.db.read(move |c| show_map(c, &aliases)).await else { return 0 };
    // normalised url -> (url, subscribe, ts)
    let mut want: HashMap<String, (String, bool, i64)> = HashMap::new();
    for doc in docs {
        let mut needed: HashSet<i64> = HashSet::new();
        for e in doc["eps"].as_array().into_iter().flatten() {
            if n(&e[7]) == 1 {
                needed.insert(n(&e[0]));
            }
        }
        for it in doc["queue"]["items"].as_array().into_iter().flatten() {
            needed.insert(n(&it[0]));
        }
        for pl in doc["playlists"].as_array().into_iter().flatten() {
            for it in pl[3].as_array().into_iter().flatten() {
                needed.insert(n(&it[0]));
            }
        }
        for m in doc["marks"].as_array().into_iter().flatten() {
            if n(&m[6]) == 0 {
                needed.insert(n(&m[1]));
            }
        }
        for (k, sh) in doc["shows"].as_array().into_iter().flatten().enumerate() {
            let url = sh[0].as_str().unwrap_or("");
            let key = norm_url(url);
            if local.contains_key(&key) {
                continue;
            }
            let sub = n(&sh[3]) == 1 && n(&sh[4]) > 0;
            if !sub && !needed.contains(&(k as i64)) {
                continue;
            }
            let w = want.entry(key).or_insert((url.to_string(), false, 0));
            // the newest decision about the subscription counts
            if n(&sh[4]) >= w.2 {
                w.1 = n(&sh[3]) == 1;
                w.2 = n(&sh[4]);
            }
        }
    }
    let mut loaded = 0;
    for (url, subscribe, _) in want.into_values() {
        if !crate::feeds::is_web(&url) || now_ms() - g.load_failed.get(&url).copied().unwrap_or(0) < LOAD_RETRY {
            continue;
        }
        match crate::feeds::load_feed(core, &url, subscribe).await {
            Ok(res) => {
                if let Some(id) = res["showId"].as_i64() {
                    g.aliases.insert(norm_url(&url), id);
                }
                loaded += 1;
            }
            Err(_) => {
                g.load_failed.insert(url, now_ms());
            }
        }
    }
    loaded
}

/// Result of a merge
#[derive(Default)]
struct Merged {
    /// Changed episodes
    eps: HashSet<i64>,
    /// Episodes that became played
    played: Vec<i64>,
    /// Shows with episodes that are not known here
    missing: HashSet<i64>,
    changed: bool,
}

/// An episode update: (statement, parameters, episode id, became played)
type Op = (&'static str, Vec<rusqlite::types::Value>, i64, bool);

const SET_POS: &str = "UPDATE episodes SET position=?, pos_ts=?, last_played=MAX(COALESCE(last_played, 0), ?) WHERE id=? AND pos_ts < ?";
// (with the time of the last listening of the other device, if it has one - an episode heard to the end there appears in 'History' here)
const SET_PLAYED: &str =
    "UPDATE episodes SET played=?, played_ts=?, last_played=CASE WHEN ? > 0 THEN MAX(COALESCE(last_played, 0), ?) ELSE last_played END WHERE id=? AND played_ts < ?";
const SET_SAVED: &str = "UPDATE episodes SET saved=?, saved_at=?, saved_ts=? WHERE id=? AND saved_ts < ?";
// ('Don't show again' in 'Continue listening': the later time wins)
const SET_CONT_HIDE: &str = "UPDATE episodes SET cont_hide=? WHERE id=? AND cont_hide < ?";
const SET_RATING: &str = "UPDATE episodes SET rating=?, rating_ts=? WHERE id=? AND rating_ts < ?";
const SET_NOTE: &str = "UPDATE episodes SET note=?, note_ts=? WHERE id=? AND note_ts < ?";
const SET_MY_CH: &str = "UPDATE episodes SET my_chapters=?, my_ch_ts=? WHERE id=? AND my_ch_ts < ?";

/// Local episode (id, position, pos_ts, played, played_ts, saved, saved_ts, cont_hide, rating_ts, note_ts, my_ch_ts) of a show by guid
fn get_ep(c: &Connection, show: i64, guid: &str) -> Result<Option<Value>> {
    crate::db::row(
        c,
        "SELECT id, position, pos_ts, played, played_ts, saved, saved_ts, cont_hide, rating_ts, note_ts, my_ch_ts FROM episodes WHERE show_id=? AND guid=?",
        params![show, guid],
    )
}

/// Takes over the newer values of all files. So that the program never waits long for the database, the comparison of the episodes happens
/// before any write (on a reading connection), and only the changes are written, in small transactions with a short pause in between. Each
/// update only applies if the value here is still older (the time stamp is part of the condition), so a change made here in the meantime is
/// never overwritten. The podcasts, the queue and the playlists follow in one short transaction at the end.
async fn merge(core: &Arc<Core>, docs: Arc<Vec<Value>>, aliases: Arc<HashMap<String, i64>>) -> Result<Merged> {
    use rusqlite::types::Value as V;
    // 1. read: local ids of the podcasts of every file and the episode values that are newer than here
    let (d2, a2) = (docs.clone(), aliases.clone());
    let (doc_ids, ops, missing) = core
        .db
        .read(move |c| {
            let local = show_map(c, &a2)?;
            let doc_ids: Vec<Vec<Option<i64>>> =
                d2.iter().map(|doc| doc["shows"].as_array().into_iter().flatten().map(|sh| local.get(&norm_url(sh[0].as_str().unwrap_or(""))).copied()).collect()).collect();
            let (mut ops, mut missing): (Vec<Op>, HashSet<i64>) = (vec![], HashSet::new());
            for (di, doc) in d2.iter().enumerate() {
                for e in doc["eps"].as_array().into_iter().flatten() {
                    let Some(Some(sid)) = doc_ids[di].get(n(&e[0]) as usize) else { continue };
                    let Some(l) = get_ep(c, *sid, &guid_of(&e[1]))? else {
                        if n(&e[3]).max(n(&e[6])).max(n(&e[9])).max(n(&e[10])).max(n(&e[12])).max(n(&e[14])).max(n(&e[16])) > 0 {
                            missing.insert(*sid);
                        }
                        continue;
                    };
                    let id = i(&l, "id");
                    let lp = n(&e[4]);
                    if n(&e[3]) > i(&l, "pos_ts") {
                        let pos = e[2].as_f64().unwrap_or(0.0).max(0.0);
                        ops.push((SET_POS, vec![V::Real(pos), V::Integer(n(&e[3])), V::Integer(lp), V::Integer(id), V::Integer(n(&e[3]))], id, false));
                    }
                    if n(&e[6]) > i(&l, "played_ts") {
                        let pl = (n(&e[5]) != 0) as i64;
                        ops.push((
                            SET_PLAYED,
                            vec![V::Integer(pl), V::Integer(n(&e[6])), V::Integer(lp), V::Integer(lp), V::Integer(id), V::Integer(n(&e[6]))],
                            id,
                            pl == 1 && i(&l, "played") == 0,
                        ));
                    }
                    if n(&e[9]) > i(&l, "saved_ts") {
                        let sv = (n(&e[7]) != 0) as i64;
                        let at = if sv == 1 { V::Integer(if n(&e[8]) > 0 { n(&e[8]) } else { now_ms() }) } else { V::Null };
                        ops.push((SET_SAVED, vec![V::Integer(sv), at, V::Integer(n(&e[9])), V::Integer(id), V::Integer(n(&e[9]))], id, false));
                    }
                    // (files of version 3.0.0 have no element 10: n() of a missing value is 0)
                    if n(&e[10]) > i(&l, "cont_hide") {
                        ops.push((SET_CONT_HIDE, vec![V::Integer(n(&e[10])), V::Integer(id), V::Integer(n(&e[10]))], id, false));
                    }
                    // (rating since 3.4.0)
                    if n(&e[12]) > i(&l, "rating_ts") {
                        let r = n(&e[11]).clamp(0, 5);
                        ops.push((SET_RATING, vec![V::Integer(r), V::Integer(n(&e[12])), V::Integer(id), V::Integer(n(&e[12]))], id, false));
                    }
                    // (note since 3.4.1)
                    if n(&e[14]) > i(&l, "note_ts") {
                        let note = crate::db::clean_note(e[13].as_str().unwrap_or(""));
                        ops.push((SET_NOTE, vec![V::Text(note), V::Integer(n(&e[14])), V::Integer(id), V::Integer(n(&e[14]))], id, false));
                    }
                    // (own chapters since 3.5.5 - cleaned again, a file may come from anywhere)
                    if n(&e[16]) > i(&l, "my_ch_ts") {
                        let list = crate::mychapters::to_text(&crate::mychapters::clean(&serde_json::from_str::<Value>(e[15].as_str().unwrap_or("")).unwrap_or(Value::Null)));
                        ops.push((SET_MY_CH, vec![V::Text(list), V::Integer(n(&e[16])), V::Integer(id), V::Integer(n(&e[16]))], id, false));
                    }
                }
            }
            Ok((doc_ids, ops, missing))
        })
        .await?;
    let mut r = Merged { missing, ..Default::default() };
    // 2. write the episode changes in portions
    let mut rest = ops;
    while !rest.is_empty() {
        let tail = rest.split_off(rest.len().min(300));
        let part = std::mem::replace(&mut rest, tail);
        let done: Vec<(i64, bool)> = core
            .db
            .write(move |c| {
                tx(c, |c| {
                    let mut out = vec![];
                    for (sql, p, id, played) in part {
                        if exec(c, sql, rusqlite::params_from_iter(p))? > 0 {
                            out.push((id, played));
                        }
                    }
                    Ok(out)
                })
            })
            .await?;
        for (id, played) in done {
            r.eps.insert(id);
            if played && !r.played.contains(&id) {
                r.played.push(id);
            }
        }
        if !rest.is_empty() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
    // 3. podcasts, queue and playlists
    let (changed, more_missing) = core.db.write(move |c| tx(c, |c| merge_rest(c, &docs, doc_ids, &aliases))).await?;
    r.missing.extend(more_missing);
    r.changed = changed || !r.eps.is_empty();
    Ok(r)
}

/// Podcasts, the queue, the playlists and the bookmarks of the other devices (in one transaction). Returns whether anything changed and the shows with
/// episodes that are not known here.
fn merge_rest(c: &Connection, docs: &[Value], mut doc_ids: Vec<Vec<Option<i64>>>, aliases: &HashMap<String, i64>) -> Result<(bool, HashSet<i64>)> {
    let (mut changed, mut missing) = (false, HashSet::new());
    // newest queue of the other devices: (ts, items, ids of the shows of its file)
    let mut queue: Option<(i64, Vec<Value>, usize)> = None;
    for (di, doc) in docs.iter().enumerate() {
        for (k, sh) in doc["shows"].as_array().into_iter().flatten().enumerate() {
            let Some(Some(id)) = doc_ids[di].get(k).copied() else { continue };
            let Some(l) = crate::db::row(c, "SELECT id, subscribed, sub_ts, auto_download, auto_ts, notify, notify_ts, aq_ts, groups_ts FROM shows WHERE id=?", [id])? else {
                doc_ids[di][k] = None; // (deleted in the meantime)
                continue;
            };
            if n(&sh[4]) > i(&l, "sub_ts") {
                let sub = (n(&sh[3]) != 0) as i64;
                exec(c, "UPDATE shows SET subscribed=?, sub_ts=?, added_at=CASE WHEN ?=1 AND subscribed=0 THEN ? ELSE added_at END WHERE id=?", params![sub, n(&sh[4]), sub, now_ms(), id])?;
                changed = true;
            }
            if n(&sh[6]) > i(&l, "auto_ts") {
                exec(c, "UPDATE shows SET auto_download=?, auto_ts=? WHERE id=?", params![(n(&sh[5]) != 0) as i64, n(&sh[6]), id])?;
                changed = true;
            }
            if n(&sh[8]) > i(&l, "notify_ts") {
                exec(c, "UPDATE shows SET notify=?, notify_ts=? WHERE id=?", params![(n(&sh[7]) != 0) as i64, n(&sh[8]), id])?;
                changed = true;
            }
            if n(&sh[10]) > i(&l, "aq_ts") {
                exec(c, "UPDATE shows SET auto_queue=?, aq_ts=? WHERE id=?", params![n(&sh[9]).clamp(0, 2), n(&sh[10]), id])?;
                changed = true;
            }
            if n(&sh[12]) > i(&l, "groups_ts") {
                let g = crate::groups::clean(&crate::groups::names_of(&sh[11]));
                exec(c, "UPDATE shows SET groups=?, groups_ts=? WHERE id=?", params![json!(g).to_string(), n(&sh[12]), id])?;
                changed = true;
            }
        }
        let q = &doc["queue"];
        let ts = n(&q["ts"]);
        if ts > 0 && queue.as_ref().is_none_or(|x| ts > x.0) {
            queue = Some((ts, q["items"].as_array().cloned().unwrap_or_default(), di));
        }
    }
    // The queue as a whole, if the newest one of the other devices is newer than the one here
    if let Some((ts, items, di)) = queue
        && ts > meta(c, "queue_ts")?
    {
        let mut want: Vec<i64> = vec![];
        for it in &items {
            let Some(Some(sid)) = doc_ids[di].get(n(&it[0]) as usize).copied() else { continue };
            match get_ep(c, sid, &guid_of(&it[1]))? {
                Some(e) if !want.contains(&i(&e, "id")) => want.push(i(&e, "id")),
                Some(_) => {}
                None => {
                    missing.insert(sid);
                }
            }
        }
        exec(c, "DELETE FROM queue", [])?;
        for (k, id) in want.iter().enumerate() {
            exec(c, "INSERT INTO queue(ord, episode_id) VALUES(?, ?)", params![k as i64 + 1, id])?;
        }
        // (the triggers set the time stamp to now - the queue keeps the one of the device it came from)
        set_meta(c, "queue_ts", ts)?;
        set_meta(c, "queue_playlist", 0)?; // (the queue of another device is no playlist of this one)
        changed = true;
    }
    if merge_playlists(c, docs, aliases, &mut missing)? {
        changed = true;
    }
    let ep_of = |c: &Connection, sid: i64, guid: &str| -> Result<Option<i64>> { Ok(get_ep(c, sid, &guid_of(&json!(guid)))?.map(|e| i(&e, "id"))) };
    if crate::bookmarks::merge(c, docs, &doc_ids, &ep_of, &mut missing)? {
        changed = true;
    }
    Ok((changed, missing))
}

/// Playlists of the other devices. The newest version of a playlist (uid) wins as a whole; episodes that are not known here yet are left
/// out for now - the playlist then keeps a time stamp 1 ms older, so that it is taken over again (complete) after their podcast was
/// updated. Returns whether anything changed.
fn merge_playlists(c: &Connection, docs: &[Value], aliases: &HashMap<String, i64>, missing: &mut HashSet<i64>) -> Result<bool> {
    struct Remote {
        name: String,
        ts: i64,
        items: Vec<Value>,
        ids: Vec<Option<i64>>,
        rules: Option<String>,
    }
    let shows = show_map(c, aliases)?;
    let (mut remote, mut gone_r): (HashMap<String, Remote>, HashMap<String, i64>) = Default::default();
    let uid_ok = |u: &str| (8..=64).contains(&u.len()) && u.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    for doc in docs {
        let ids: Vec<Option<i64>> = doc["shows"].as_array().into_iter().flatten().map(|sh| shows.get(&norm_url(sh[0].as_str().unwrap_or(""))).copied()).collect();
        for g in doc["plGone"].as_array().into_iter().flatten() {
            if let Some(u) = g[0].as_str()
                && n(&g[1]) > gone_r.get(u).copied().unwrap_or(0)
            {
                gone_r.insert(u.to_string(), n(&g[1]));
            }
        }
        for pl in doc["playlists"].as_array().into_iter().flatten() {
            let (Some(uid), ts) = (pl[0].as_str(), n(&pl[2])) else { continue };
            if !uid_ok(uid) || ts <= 0 {
                continue;
            }
            if remote.get(uid).is_none_or(|o| ts > o.ts) {
                let name: String = pl[1].as_str().filter(|x| !x.is_empty()).unwrap_or("Playlist").chars().take(200).collect();
                let rules = crate::smartlist::clean(&pl[4]).map(|r| r.to_string());
                remote.insert(uid.to_string(), Remote { name, ts, items: pl[3].as_array().cloned().unwrap_or_default(), ids: ids.clone(), rules });
            }
        }
    }
    if remote.is_empty() && gone_r.is_empty() {
        return Ok(false);
    }
    let mut local: HashMap<String, Value> =
        rows(c, "SELECT id, uid, name, updated_at, rules FROM playlists WHERE uid IS NOT NULL", [])?.into_iter().map(|p| (s(&p, "uid").to_string(), p)).collect();
    let gone_l: HashMap<String, i64> = rows(c, "SELECT uid, ts FROM playlist_gone", [])?.iter().map(|g| (s(g, "uid").to_string(), i(g, "ts"))).collect();
    let mut changed = false;
    for (uid, ts) in &gone_r {
        let l = local.get(uid).cloned();
        let older = l.as_ref().is_none_or(|l| i(l, "updated_at") <= *ts);
        if let Some(l) = l.filter(|l| i(l, "updated_at") <= *ts) {
            exec(c, "DELETE FROM playlists WHERE id=?", [i(&l, "id")])?;
            exec(c, "UPDATE sync_meta SET v=0 WHERE k='queue_playlist' AND v=?", [i(&l, "id")])?;
            local.remove(uid);
            changed = true;
        }
        if older {
            exec(c, "INSERT OR REPLACE INTO playlist_gone(uid, ts) VALUES(?, ?)", params![uid, (*ts).max(gone_l.get(uid).copied().unwrap_or(0))])?;
        }
    }
    for (uid, p) in remote {
        if gone_r.get(&uid).copied().unwrap_or(0) >= p.ts || gone_l.get(&uid).copied().unwrap_or(0) >= p.ts {
            continue;
        }
        let l = local.get(&uid);
        if l.is_some_and(|l| i(l, "updated_at") >= p.ts) {
            continue;
        }
        let (mut want, mut complete) = (vec![], true);
        for it in &p.items {
            let Some(Some(sid)) = p.ids.get(n(&it[0]) as usize).copied() else {
                complete = false;
                continue;
            };
            match get_ep(c, sid, &guid_of(&it[1]))? {
                Some(e) => {
                    if !want.contains(&i(&e, "id")) {
                        want.push(i(&e, "id"));
                    }
                }
                None => {
                    complete = false;
                    missing.insert(sid);
                }
            }
        }
        let ts = if complete { p.ts } else { p.ts - 1 };
        if let Some(l) = l {
            let cur: Vec<i64> = crate::db::col(c, "SELECT episode_id FROM playlist_items WHERE playlist_id=? ORDER BY ord", [i(l, "id")])?;
            let lr = l["rules"].as_str().and_then(|t| serde_json::from_str::<Value>(t).ok()).and_then(|v| crate::smartlist::clean(&v)).map(|r| r.to_string());
            if s(l, "name") == p.name && cur == want && lr == p.rules {
                if i(l, "updated_at") != ts {
                    exec(c, "UPDATE playlists SET updated_at=? WHERE id=?", params![ts, i(l, "id")])?;
                }
                continue;
            }
        }
        let id = match l {
            Some(l) => {
                exec(c, "UPDATE playlists SET name=?, updated_at=?, rules=? WHERE id=?", params![p.name, ts, p.rules, i(l, "id")])?;
                i(l, "id")
            }
            None => {
                exec(c, "INSERT INTO playlists(name, created_at, updated_at, uid, rules) VALUES(?, ?, ?, ?, ?)", params![p.name, p.ts, ts, uid, p.rules])?;
                c.last_insert_rowid()
            }
        };
        exec(c, "DELETE FROM playlist_items WHERE playlist_id=?", [id])?;
        for (k, e) in want.iter().enumerate() {
            exec(c, "INSERT INTO playlist_items(playlist_id, episode_id, ord) VALUES(?, ?, ?)", params![id, e, k as i64 + 1])?;
        }
        changed = true;
    }
    Ok(changed)
}

/// Settings: per setting the newest value of all devices that synchronise their settings; the ones newer than here are taken over (with
/// their time stamps, see Core::set_settings)
fn merge_settings(core: &Arc<Core>, g: &mut Inner, docs: &[Value]) {
    let Some(mine) = g.cfg.as_ref().and_then(|c| c.settings.clone()) else { return };
    let (mut values, mut ts) = (Map::new(), Map::new());
    for doc in docs {
        let st = &doc["settings"];
        let (Some(v), Some(t)) = (st["values"].as_object(), st["ts"].as_object()) else { continue };
        for k in mine["values"].as_object().into_iter().flatten().map(|(k, _)| k) {
            let tt = t.get(k).map(n).unwrap_or(0);
            if v.contains_key(k) && tt > n(&mine["ts"][k]) && tt > ts.get(k).map(n).unwrap_or(0) {
                values.insert(k.clone(), v[k].clone());
                ts.insert(k.clone(), json!(tt));
            }
        }
    }
    if values.is_empty() {
        return;
    }
    // (noted here at once, so that the next round does not report them again)
    if let Some(cfg) = g.cfg.as_mut() {
        let mut m = mine.clone();
        for (k, v) in &values {
            m["values"][k] = v.clone();
        }
        for (k, v) in &ts {
            m["ts"][k] = v.clone();
        }
        cfg.settings = Some(m);
    }
    core.sync.take_settings(core, Value::Object(values), ts);
}

/// Creates a folder store for the folder `dir`
pub fn folder_store(dir: PathBuf, device_id: &str) -> Store {
    Store::Folder(FolderStore { own: format!("{device_id}.json.gz"), dir, device_id: device_id.to_string() })
}

/// Does the database have a show with this id? (used by the tests)
#[allow(dead_code)]
fn has_show(c: &Connection, id: i64) -> bool {
    one::<i64, _>(c, "SELECT 1 FROM shows WHERE id=?", [id]).ok().flatten().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_gzip() {
        assert!(is_sync_file("0123456789abcdef0123456789abcdef.json.gz"));
        assert!(!is_sync_file("0123456789ABCDEF0123456789abcdef.json.gz"));
        assert!(!is_sync_file("x.json.gz"));
        let gz = gzip(b"hello").unwrap();
        assert_eq!(gunzip(&gz).unwrap(), b"hello");
    }

    #[test]
    fn merge_two_databases() {
        // Device A: a subscribed show with a played episode, a saved one, a queue and a playlist; device B knows the same show and episodes
        let dir = std::env::temp_dir().join(format!("podcasts-sync-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = crate::db::Db::open(&dir.join("a.db")).unwrap();
        let b = crate::db::Db::open(&dir.join("b.db")).unwrap();
        let setup = |c: &Connection| -> Result<()> {
            exec(c, "INSERT INTO shows(id, feed_url, title, added_at) VALUES(1, 'https://x.org/feed', 'X', 1)", [])?;
            for (id, guid) in [(1, "g1"), (2, "g2")] {
                exec(c, "INSERT INTO episodes(id, show_id, guid, title, audio_url, pub_date) VALUES(?, 1, ?, 't', 'https://x.org/a.mp3', 1)", params![id, guid])?;
            }
            Ok(())
        };
        a.w(setup).unwrap();
        b.w(setup).unwrap();
        a.w(|c| {
            exec(c, "UPDATE shows SET subscribed=1 WHERE id=1", [])?;
            exec(c, "UPDATE episodes SET played=1 WHERE id=1", [])?;
            exec(c, "UPDATE episodes SET saved=1, saved_at=5 WHERE id=2", [])?;
            exec(c, "UPDATE episodes SET rating=4, note='Good one' WHERE id=2", [])?;
            exec(c, "UPDATE shows SET groups='[\"News\"]' WHERE id=1", [])?;
            exec(c, "UPDATE shows SET auto_queue=2 WHERE id=1", [])?;
            exec(c, "INSERT INTO queue(ord, episode_id) VALUES(1, 2)", [])?;
            exec(c, "INSERT INTO playlists(name, created_at, updated_at, uid) VALUES('L', 1, 1, '0123456789abcdef')", [])?;
            exec(c, "INSERT INTO playlist_items(playlist_id, episode_id, ord) VALUES(1, 1, 1)", [])?;
            exec(c, "UPDATE playlists SET updated_at=10 WHERE id=1", [])?;
            // (a smart playlist: only its rules travel)
            exec(c, r#"INSERT INTO playlists(name, created_at, updated_at, uid, rules) VALUES('S', 1, 7, 'fedcba9876543210', '{"match":"all","conds":[{"k":"state","v":"unplayed"}],"sort":"oldest","limit":3}')"#, [])?;
            Ok(())
        })
        .unwrap();
        let doc = a.r(snapshot).unwrap();
        let docs = vec![doc.clone()];
        let ids: Vec<Vec<Option<i64>>> = vec![vec![Some(1)]];
        b.w(|c| {
            // episode values (the ops of merge, applied directly here)
            let e = &doc["eps"];
            assert_eq!(e.as_array().unwrap().len(), 2);
            // (the rating travels with its time stamp: elements 11 and 12)
            let rated = e.as_array().unwrap().iter().find(|x| x[1] == "g2").unwrap();
            assert_eq!(rated[11], 4);
            assert!(n(&rated[12]) > 0);
            assert_eq!(rated[13], "Good one");
            assert!(n(&rated[14]) > 0);
            let (changed, missing) = tx(c, |c| merge_rest(c, &docs, ids.clone(), &HashMap::new()))?;
            assert!(changed);
            assert!(missing.is_empty());
            Ok(())
        })
        .unwrap();
        b.r(|c| {
            assert_eq!(one::<i64, _>(c, "SELECT subscribed FROM shows WHERE id=1", [])?, Some(1));
            assert_eq!(crate::db::col::<i64, _>(c, "SELECT episode_id FROM queue ORDER BY ord", [])?, vec![2]);
            assert_eq!(one::<i64, _>(c, "SELECT auto_queue FROM shows WHERE id=1", [])?, Some(2));
            assert_eq!(one::<String, _>(c, "SELECT groups FROM shows WHERE id=1", [])?, Some("[\"News\"]".into()), "groups taken over");
            assert_eq!(one::<String, _>(c, "SELECT name FROM playlists WHERE uid='0123456789abcdef'", [])?.as_deref(), Some("L"));
            assert_eq!(one::<String, _>(c, "SELECT rules FROM playlists WHERE uid='0123456789abcdef'", [])?, None);
            let sid = one::<i64, _>(c, "SELECT id FROM playlists WHERE uid='fedcba9876543210'", [])?.unwrap();
            let rules = crate::smartlist::rules_of(c, sid)?.unwrap();
            assert_eq!(rules["sort"], "oldest");
            assert_eq!(rules["limit"], 3);
            // (on B episode 1 is unplayed too: both unplayed episodes, the oldest first)
            assert_eq!(crate::smartlist::ids(c, &rules)?, vec![1, 2]);
            assert!(has_show(c, 1));
            Ok(())
        })
        .unwrap();
        drop((a, b));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
