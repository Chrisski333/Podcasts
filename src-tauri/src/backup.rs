//! Backup and restore: all data of the program in one file, to keep it safe or to move it to another computer.
//!
//! A backup file (extension .podcastsbackup) is gzip-compressed and holds
//!   1. one line of JSON: { format, version, app, created, device, shows, episodes, bookmarks, settings } - the description shown before
//!      a restore, and the settings,
//!   2. then the SQLite database (a copy made with VACUUM INTO): subscriptions, episodes with their listening progress, Up next,
//!      playlists, bookmarks, statistics, the hidden podcasts of 'Discover', ...
//!
//! Not included, on purpose:
//!   - downloaded episodes (far too large; after a restore on the same computer they are found again, elsewhere they can be downloaded),
//!   - passwords and keys: the logins of private feeds keep only the user name, the settings of the synchronisation (folder, WordPress,
//!     gpodder) stay out completely - a backup file must not open any account to whoever gets hold of it,
//!   - data that is loaded again by itself (the search index of the transcripts, the cache of chapters and transcripts, covers).
//!
//! Restoring replaces the database while the program runs (SQLite's backup function, see Db::replace_with) and takes over the settings,
//! except those that belong to this device (device id, download folder, synchronisation). The UI then loads everything anew.
//!
//! Automatic backups (setting 'autoBackup', off by default): once a week into the folder 'Backups' of the data folder (on iOS: the
//! 'Documents' folder, which the Files app shows); the newest KEEP_AUTO are kept.

use crate::core::{Core, lock, now_ms};
use crate::db::{exec, one, rows, s};
use anyhow::{Result, anyhow, bail};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

/// File extension of backups
pub const EXT: &str = "podcastsbackup";
/// Marker in the first line of a backup file
const FORMAT: &str = "mediaverse-podcasts-backup";
/// Version of the file format (a newer program can read older files; a file of a newer format is refused)
const VERSION: i64 = 1;
/// Number of automatic backups kept
pub const KEEP_AUTO: usize = 5;
/// Interval of the automatic backups
const AUTO_EVERY_MS: i64 = 7 * 24 * 3600 * 1000;
/// Largest size of an unpacked backup (protection against broken or manipulated files)
const MAX_SIZE: u64 = 4 << 30;

/// Settings that are not written into a backup: secrets and the setup of the synchronisation (gp*, wp*, syncDir, syncSettings) and
/// values of this device
fn private_setting(k: &str) -> bool {
    k.starts_with("gp") || k.starts_with("wp") || matches!(k, "syncDir" | "syncSettings" | "deviceId" | "setTs")
}

/// Settings of a backup that a restore does not take over (besides the private ones): they belong to the device or describe its state
fn device_setting(k: &str) -> bool {
    private_setting(k) || matches!(k, "downloadDir" | "updateLast" | "lastRefresh" | "prevRefresh" | "autoBackup")
}

/// A backup file that was read and checked, waiting for the user to confirm the restore: the extracted database and the description
struct Pending {
    db: PathBuf,
    meta: Value,
}
static PENDING: LazyLock<Mutex<Option<Pending>>> = LazyLock::new(Default::default);

/// Folder of the automatic backups: 'Backups' in the data folder; on iOS in the 'Documents' folder (visible in the Files app)
pub fn folder(core: &Arc<Core>) -> PathBuf {
    #[cfg(target_os = "ios")]
    {
        use tauri::Manager;
        if let Ok(d) = core.app.path().document_dir() {
            return d.join("Backups");
        }
    }
    core.data.join("Backups")
}

/// File name of a backup made now: Podcasts-Backup-2026-12-28.podcastsbackup (automatic ones with the time: ...-auto-2026-12-28-1530)
fn file_name(auto: bool) -> String {
    let now = chrono::Local::now();
    if auto {
        format!("Podcasts-Backup-auto-{}.{EXT}", now.format("%Y-%m-%d-%H%M"))
    } else {
        format!("Podcasts-Backup-{}.{EXT}", now.format("%Y-%m-%d"))
    }
}

/// Creates a backup and returns the bytes of the file
pub async fn create(core: &Arc<Core>) -> Result<Vec<u8>> {
    let r: u64 = rand::random();
    let tmp = core.data.join(format!("backup-{r:016x}.db"));
    let t2 = tmp.clone();
    // A consistent copy of the database (VACUUM INTO writes a compact new file; the writing connection keeps others from changing it
    // meanwhile)
    core.db.write(move |c| exec(c, "VACUUM INTO ?", [t2.to_string_lossy()]).map(|_| ())).await?;
    let settings = {
        let s = core.set();
        s.v.iter().filter(|(k, _)| !private_setting(k)).map(|(k, v)| (k.clone(), v.clone())).collect::<Map<String, Value>>()
    };
    let version = core.version.clone();
    let t3 = tmp.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        // Remove what must not or need not be in the file: the sealed passwords of private feeds, the search index and the cache
        let (shows, episodes, bookmarks) = {
            let c = Connection::open(&t3)?;
            c.execute_batch(
                "UPDATE feed_auth SET secret=''; DELETE FROM tr_fts; DELETE FROM tr_indexed; DELETE FROM ext_cache; VACUUM;",
            )?;
            let n = |q: &str| one::<i64, _>(&c, q, []).map(|v| v.unwrap_or(0));
            (
                n("SELECT COUNT(*) FROM shows WHERE subscribed=1")?,
                n("SELECT COUNT(*) FROM episodes")?,
                n("SELECT COUNT(*) FROM bookmarks WHERE deleted=0")?,
            )
        };
        let meta = json!({
            "format": FORMAT,
            "version": VERSION,
            "app": version,
            "created": now_ms(),
            "device": gethostname::gethostname().to_string_lossy(),
            "shows": shows,
            "episodes": episodes,
            "bookmarks": bookmarks,
            "settings": settings,
        });
        let db = std::fs::read(&t3)?;
        let mut gz = GzEncoder::new(Vec::with_capacity(db.len() / 3), Compression::default());
        gz.write_all(serde_json::to_string(&meta)?.as_bytes())?;
        gz.write_all(b"\n")?;
        gz.write_all(&db)?;
        Ok(gz.finish()?)
    })
    .await
    .map_err(|e| anyhow!(e));
    let _ = tokio::fs::remove_file(&tmp).await;
    res?
}

/// Reads a backup file and checks it; the database goes into a temporary file. Returns the description (without the settings).
/// Errors: "BAD_BACKUP" (not a backup or damaged), "NEWER_BACKUP" (made by a newer version with a newer file format)
fn unpack(data: &[u8], tmp: &Path) -> Result<Value> {
    let mut gz = GzDecoder::new(data).take(MAX_SIZE);
    let mut all = Vec::new();
    gz.read_to_end(&mut all).map_err(|_| anyhow!("BAD_BACKUP"))?;
    let nl = all.iter().position(|&b| b == b'\n').ok_or_else(|| anyhow!("BAD_BACKUP"))?;
    let meta: Value = serde_json::from_slice(&all[..nl]).map_err(|_| anyhow!("BAD_BACKUP"))?;
    if meta["format"] != FORMAT {
        bail!("BAD_BACKUP");
    }
    if meta["version"].as_i64().unwrap_or(0) > VERSION {
        bail!("NEWER_BACKUP");
    }
    std::fs::write(tmp, &all[nl + 1..])?;
    // The database must be intact and be a database of this program
    let ok = (|| -> Result<bool> {
        let c = Connection::open_with_flags(tmp, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let check = one::<String, _>(&c, "PRAGMA quick_check", [])?.unwrap_or_default();
        let tables = one::<i64, _>(&c, "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('shows','episodes','queue')", [])?;
        Ok(check == "ok" && tables == Some(3))
    })()
    .unwrap_or(false);
    if !ok {
        let _ = std::fs::remove_file(tmp);
        bail!("BAD_BACKUP");
    }
    Ok(meta)
}

/// Prepares the restore of a backup file: reads and checks it and returns its description { created, app, device, shows, episodes,
/// bookmarks } for the confirmation; restore() then applies it
pub async fn prepare(core: &Arc<Core>, file: &Path) -> Result<Value> {
    cancel(core);
    let data = tokio::fs::read(file).await?;
    let r: u64 = rand::random();
    let tmp = core.data.join(format!("restore-{r:016x}.db"));
    let t2 = tmp.clone();
    let meta = tokio::task::spawn_blocking(move || unpack(&data, &t2)).await.map_err(|e| anyhow!(e))??;
    let mut info = meta.clone();
    if let Some(o) = info.as_object_mut() {
        o.remove("settings");
    }
    *lock(&PENDING) = Some(Pending { db: tmp, meta });
    Ok(info)
}

/// Discards a prepared restore
pub fn cancel(_core: &Arc<Core>) {
    if let Some(p) = lock(&PENDING).take() {
        let _ = std::fs::remove_file(&p.db);
    }
}

/// Applies the prepared restore: stops the downloads, replaces the database, takes over the settings, then repairs what refers to this
/// device (downloaded files, logins). The UI loads everything anew afterwards.
pub async fn restore(core: &Arc<Core>) -> Result<Value> {
    let Some(p) = lock(&PENDING).take() else { bail!("BAD_BACKUP") };
    // Running and waiting downloads end first (they would write into episodes of the old database)
    let active: Vec<i64> = lock(&core.dl.active).keys().copied().collect();
    for id in active {
        crate::downloads::cancel(core, id);
    }
    // The logins of private feeds on this device (by feed address): a backup has none of the passwords
    let logins = core
        .db
        .read(|c| rows(c, "SELECT s.feed_url, a.user, a.secret FROM feed_auth a JOIN shows s ON s.id = a.show_id", []))
        .await
        .unwrap_or_default();
    let db = core.db.clone();
    let src = p.db.clone();
    let res = tokio::task::spawn_blocking(move || db.replace_with(&src)).await.map_err(|e| anyhow!(e));
    let _ = tokio::fs::remove_file(&p.db).await;
    res??;
    // Settings of the backup, except those of this device
    if let Some(o) = p.meta["settings"].as_object() {
        let take: Map<String, Value> = o.iter().filter(|(k, _)| !device_setting(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        core.set_settings(&Value::Object(take), None);
        crate::platform::apply_theme(core);
    }
    let dl_root = core.dl_dir();
    core.db
        .write(move |c| {
            // Downloads: waiting/running ones of the backup are gone; finished ones only count if their file is here
            exec(c, "UPDATE episodes SET dl_state=NULL WHERE dl_state IN ('queued','downloading')", [])?;
            for r in rows(c, "SELECT id, dl_path FROM episodes WHERE dl_state='done'", [])? {
                let path = s(&r, "dl_path");
                let p = Path::new(path);
                let found = !path.is_empty() && (p.is_file() || (p.is_relative() && dl_root.join(p).is_file()));
                if !found {
                    exec(c, "UPDATE episodes SET dl_state=NULL, dl_path=NULL, dl_size=NULL, dl_at=NULL WHERE id=?", [r["id"].as_i64().unwrap_or(0)])?;
                }
            }
            // Logins: the password of this device for the same feed address is used again
            for l in &logins {
                let url = crate::feeds::norm_url(s(l, "feed_url"));
                for r in rows(c, "SELECT a.show_id, s.feed_url FROM feed_auth a JOIN shows s ON s.id = a.show_id WHERE a.secret=''", [])? {
                    if crate::feeds::norm_url(s(&r, "feed_url")) == url {
                        exec(c, "UPDATE feed_auth SET user=?, secret=? WHERE show_id=?", rusqlite::params![s(l, "user"), s(l, "secret"), r["show_id"].as_i64()])?;
                    }
                }
            }
            // Everything counts as changed for the synchronisation (the other devices get the restored state where it is newer)
            exec(c, "UPDATE sync_meta SET v=? WHERE k='dirty'", [now_ms()])?;
            Ok(())
        })
        .await?;
    core.data_changed("all");
    crate::downloads::pump(core);
    let info = json!({ "shows": p.meta["shows"], "episodes": p.meta["episodes"] });
    Ok(info)
}

/// The automatic backups in the folder: [{ name, size, created }], newest first
pub fn list(core: &Arc<Core>) -> Vec<Value> {
    let mut v: Vec<(i64, Value)> = std::fs::read_dir(folder(core))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.ends_with(&format!(".{EXT}")) {
                return None;
            }
            let m = e.metadata().ok()?;
            let at = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
            Some((at, json!({ "name": name, "size": m.len(), "created": at })))
        })
        .collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    v.into_iter().map(|(_, x)| x).collect()
}

/// A backup of the folder by its name (only plain file names of backups, no paths)
pub fn in_folder(core: &Arc<Core>, name: &str) -> Option<PathBuf> {
    let ok = name.ends_with(&format!(".{EXT}")) && !name.contains(['/', '\\']) && !name.starts_with('.');
    let p = folder(core).join(name);
    (ok && p.is_file()).then_some(p)
}

/// Writes a backup into the folder (automatic backups, and the 'Back up now' of iOS) and removes the oldest automatic ones beyond KEEP_AUTO
pub async fn write_to_folder(core: &Arc<Core>, auto: bool) -> Result<String> {
    let data = create(core).await?;
    let dir = folder(core);
    tokio::fs::create_dir_all(&dir).await?;
    let name = file_name(auto);
    let tmp = dir.join(format!(".{name}.tmp"));
    tokio::fs::write(&tmp, data).await?;
    tokio::fs::rename(&tmp, dir.join(&name)).await?;
    let autos: Vec<String> =
        list(core).into_iter().filter_map(|v| v["name"].as_str().map(String::from)).filter(|n| n.starts_with("Podcasts-Backup-auto-")).collect();
    for old in autos.iter().skip(KEEP_AUTO) {
        let _ = tokio::fs::remove_file(dir.join(old)).await;
    }
    Ok(name)
}

/// Checked regularly (see lib.rs): makes an automatic backup if the setting is on and the newest one is older than a week
pub async fn auto_tick(core: &Arc<Core>) {
    if !core.set().b("autoBackup") {
        return;
    }
    let newest = list(core)
        .iter()
        .filter(|v| v["name"].as_str().is_some_and(|n| n.starts_with("Podcasts-Backup-auto-")))
        .filter_map(|v| v["created"].as_i64())
        .max()
        .unwrap_or(0);
    if now_ms() - newest < AUTO_EVERY_MS {
        return;
    }
    if let Err(e) = write_to_folder(core, true).await {
        eprintln!("Automatic backup: {e}");
    }
}

/// Makes a backup and lets the user save it (save dialog; on iOS into the folder). Returns { name } or null if cancelled.
pub async fn save(core: &Arc<Core>, title: &str) -> Result<Value> {
    if cfg!(target_os = "ios") {
        let name = write_to_folder(core, false).await?;
        return Ok(json!({ "name": name, "folder": true }));
    }
    let data = create(core).await?;
    let dir = {
        use tauri::Manager;
        core.app.path().document_dir().ok()
    };
    match crate::platform::save_bytes(core, title, dir, &file_name(false), ("Podcasts backup", &[EXT]), data, None).await? {
        Some(name) => Ok(json!({ "name": name })),
        None => Ok(Value::Null),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A backup file is read back with its description and an intact database; other files are refused
    #[test]
    fn pack_unpack() {
        let dir = std::env::temp_dir().join(format!("podcasts-backup-test-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("a.db");
        let db = crate::db::Db::open(&src).unwrap();
        db.w(|c| exec(c, "INSERT INTO shows(feed_url, title, subscribed) VALUES('https://x/feed', 'X', 1)", []).map(|_| ())).unwrap();
        let copy = dir.join("copy.db");
        db.w(|c| exec(c, "VACUUM INTO ?", [copy.to_string_lossy()]).map(|_| ())).unwrap();
        let meta = json!({ "format": FORMAT, "version": 1, "shows": 1 });
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(format!("{meta}\n").as_bytes()).unwrap();
        gz.write_all(&std::fs::read(&copy).unwrap()).unwrap();
        let bytes = gz.finish().unwrap();

        let out = dir.join("out.db");
        let m = unpack(&bytes, &out).unwrap();
        assert_eq!(m["shows"], 1);
        // restore into another database
        let other = crate::db::Db::open(&dir.join("b.db")).unwrap();
        other.replace_with(&out).unwrap();
        let n = other.r(|c| one::<String, _>(c, "SELECT title FROM shows", [])).unwrap();
        assert_eq!(n.as_deref(), Some("X"));

        assert_eq!(unpack(b"not a backup", &out).unwrap_err().to_string(), "BAD_BACKUP");
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(format!("{}\n", json!({ "format": FORMAT, "version": 99 })).as_bytes()).unwrap();
        assert_eq!(unpack(&gz.finish().unwrap(), &out).unwrap_err().to_string(), "NEWER_BACKUP");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_filter() {
        assert!(private_setting("wpSecret") && private_setting("gpPass") && private_setting("syncDir") && private_setting("deviceId"));
        assert!(!private_setting("theme") && !private_setting("skipBack"));
        assert!(device_setting("downloadDir") && !device_setting("lang"));
    }
}
