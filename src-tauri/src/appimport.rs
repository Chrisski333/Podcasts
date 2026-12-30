//! Import from other podcast apps (since 3.5.2): subscriptions and what was heard - played episodes, playback positions, favourites and
//! the time of the last playback - from the database of another app. An OPML file only holds the subscriptions; this keeps the history
//! when moving to this app.
//!
//! Supported (recognised by their tables, so the file name does not matter):
//! - AntennaPod: Settings → Import/Export → "Database export" (an SQLite file `AntennaPodBackup-<date>.db`). Tables Feeds (download_url =
//!   feed address, state 0 = subscribed), FeedItems (item_identifier = guid, read 1 = played), FeedMedia (position and
//!   last_played_time / playback_completion_date in ms) and Favorites.
//! - Pocket Casts: the database export of the Android app ("Export database", an SQLite file, also inside a zip file). Tables podcasts and
//!   podcast_episodes (played_up_to in seconds, playing_status 3 = completed, starred, last_playback_interaction_date in ms). Pocket Casts
//!   keeps no feed addresses: its podcasts are found by their title among the podcasts of this app, so its OPML export should be imported
//!   first; its episodes are found by the address of their audio file, else by their title.
//! - Apple Podcasts on the Mac: the file MTLibrary.sqlite (in ~/Library/Group Containers/243LU875E5.groups.com.apple.podcasts/Documents,
//!   which the file dialog opens on macOS). Core Data tables ZMTPODCAST (ZFEEDURL, ZSUBSCRIBED) and ZMTEPISODE (ZGUID, ZENCLOSUREURL,
//!   ZPLAYHEAD in seconds, ZHASBEENPLAYED, ZLASTDATEPLAYED in seconds since 2001).
//!
//! Columns a version of an app does not have are read as empty, so older and newer exports work as far as they can.
//!
//! The import runs in two steps: `read` (file dialog, recognising the app, a summary for the UI) and `run` (optionally subscribing the
//! podcasts subscribed there, then applying the history). Local data win where they are 'further': an episode played here stays played,
//! a position is only taken if it is later than the one here, a favourite is only added. Episodes of podcasts that are not in this app
//! cannot be matched and are counted as 'not found'.

use crate::core::{Core, lock, now_ms};
use crate::feeds::norm_url;
use anyhow::{Result, bail};
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// A podcast of the other app
#[derive(Debug, Clone, PartialEq)]
pub struct SrcShow {
    pub url: String,
    pub title: String,
    pub subscribed: bool,
}

/// What was heard of an episode in the other app
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SrcEp {
    pub show_url: String,
    pub show_title: String,
    pub guid: String,
    pub audio: String,
    pub title: String,
    /// position in seconds (0 = none)
    pub pos: f64,
    pub played: bool,
    /// time of the last playback (ms since 1970, 0 = unknown)
    pub last: i64,
    pub fav: bool,
}

/// The contents of an export: the app ('antennapod', 'pocketcasts', 'apple'), its podcasts and episodes
#[derive(Debug, Clone, Default)]
pub struct Export {
    pub app: String,
    pub shows: Vec<SrcShow>,
    pub eps: Vec<SrcEp>,
}

/// The export read by `read`, waiting for `run`
static PENDING: Mutex<Option<Export>> = Mutex::new(None);

/// Seconds between 1970 and 2001 (the epoch of Core Data)
const APPLE_EPOCH: i64 = 978_307_200;
/// At most this many podcasts are subscribed in one import
const MAX_SUBSCRIBE: usize = 500;

/// The columns of a table (lower case)
fn columns(c: &Connection, table: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    if let Ok(mut st) = c.prepare(&format!("PRAGMA table_info(\"{table}\")"))
        && let Ok(rs) = st.query_map([], |r| r.get::<_, String>(1))
    {
        out.extend(rs.flatten().map(|s| s.to_ascii_lowercase()));
    }
    out
}

/// `alias.col` if the table has the column, else NULL (for columns that older or newer versions of an app do not have)
fn col(cols: &HashSet<String>, alias: &str, name: &str) -> String {
    if cols.contains(&name.to_ascii_lowercase()) { format!("{alias}.{name}") } else { "NULL".into() }
}

/// A text of a row (NULL and other types as '')
fn txt(r: &rusqlite::Row, i: usize) -> String {
    match r.get_ref(i) {
        Ok(rusqlite::types::ValueRef::Text(t)) => String::from_utf8_lossy(t).trim().to_string(),
        _ => String::new(),
    }
}
/// A number of a row (NULL and text as 0)
fn num(r: &rusqlite::Row, i: usize) -> f64 {
    match r.get_ref(i) {
        Ok(rusqlite::types::ValueRef::Integer(n)) => n as f64,
        Ok(rusqlite::types::ValueRef::Real(x)) => x,
        _ => 0.0,
    }
}

/// Reads the database of another app (recognised by its tables)
pub fn read_db(c: &Connection) -> Result<Export> {
    let has = |t: &str| !columns(c, t).is_empty();
    if has("Feeds") && has("FeedItems") && has("FeedMedia") {
        read_antennapod(c)
    } else if has("podcast_episodes") && has("podcasts") {
        read_pocketcasts(c)
    } else if has("ZMTEPISODE") && has("ZMTPODCAST") {
        read_apple(c)
    } else {
        bail!("unknown")
    }
}

fn read_antennapod(c: &Connection) -> Result<Export> {
    let (fc, ic, mc) = (columns(c, "Feeds"), columns(c, "FeedItems"), columns(c, "FeedMedia"));
    let state = col(&fc, "f", "state");
    let title = format!("COALESCE(NULLIF({}, ''), f.title)", col(&fc, "f", "custom_title"));
    // (state 0 = subscribed; older versions without the column only kept subscribed feeds)
    let shows = c
        .prepare(&format!("SELECT f.download_url, {title}, COALESCE({state}, 0) FROM Feeds f"))?
        .query_map([], |r| Ok(SrcShow { url: txt(r, 0), title: txt(r, 1), subscribed: num(r, 2) == 0.0 }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let fav = if columns(c, "Favorites").is_empty() { "0".to_string() } else { "EXISTS(SELECT 1 FROM Favorites v WHERE v.feeditem = i.id)".into() };
    let last = format!("MAX(COALESCE({}, 0), COALESCE({}, 0))", col(&mc, "m", "last_played_time"), col(&mc, "m", "playback_completion_date"));
    let sql = format!(
        "SELECT f.download_url, {title}, {guid}, m.download_url, i.title, COALESCE(m.position, 0), COALESCE(i.read, 0), {last}, {fav}
         FROM FeedItems i JOIN Feeds f ON f.id = i.feed LEFT JOIN FeedMedia m ON m.feeditem = i.id
         WHERE i.read = 1 OR m.position > 0 OR {fav}",
        guid = col(&ic, "i", "item_identifier"),
    );
    let eps = c
        .prepare(&sql)?
        .query_map([], |r| {
            Ok(SrcEp {
                show_url: txt(r, 0),
                show_title: txt(r, 1),
                guid: txt(r, 2),
                audio: txt(r, 3),
                title: txt(r, 4),
                pos: num(r, 5) / 1000.0,
                played: num(r, 6) == 1.0,
                last: num(r, 7) as i64,
                fav: num(r, 8) != 0.0,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Export { app: "antennapod".into(), shows, eps })
}

fn read_pocketcasts(c: &Connection) -> Result<Export> {
    let (pc, ec) = (columns(c, "podcasts"), columns(c, "podcast_episodes"));
    let shows = c
        .prepare(&format!("SELECT p.title, COALESCE({}, 1) FROM podcasts p", col(&pc, "p", "subscribed")))?
        .query_map([], |r| Ok(SrcShow { url: String::new(), title: txt(r, 0), subscribed: num(r, 1) != 0.0 }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let (status, upto, starred) = (col(&ec, "e", "playing_status"), col(&ec, "e", "played_up_to"), col(&ec, "e", "starred"));
    let sql = format!(
        "SELECT p.title, e.download_url, e.title, COALESCE({upto}, 0), COALESCE({status}, 1), COALESCE({last}, 0), COALESCE({starred}, 0)
         FROM podcast_episodes e LEFT JOIN podcasts p ON p.uuid = e.podcast_id
         WHERE {status} IN (2, 3) OR {upto} > 0 OR {starred} = 1",
        last = col(&ec, "e", "last_playback_interaction_date"),
    );
    let eps = c
        .prepare(&sql)?
        .query_map([], |r| {
            Ok(SrcEp {
                show_title: txt(r, 0),
                audio: txt(r, 1),
                title: txt(r, 2),
                pos: num(r, 3),
                played: num(r, 4) == 3.0,
                last: num(r, 5) as i64,
                fav: num(r, 6) != 0.0,
                ..Default::default()
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Export { app: "pocketcasts".into(), shows, eps })
}

fn read_apple(c: &Connection) -> Result<Export> {
    let (pc, ec) = (columns(c, "ZMTPODCAST"), columns(c, "ZMTEPISODE"));
    let shows = c
        .prepare(&format!("SELECT {}, p.ZTITLE, COALESCE({}, 1) FROM ZMTPODCAST p", col(&pc, "p", "ZFEEDURL"), col(&pc, "p", "ZSUBSCRIBED")))?
        .query_map([], |r| Ok(SrcShow { url: txt(r, 0), title: txt(r, 1), subscribed: num(r, 2) != 0.0 }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let (head, played, last) = (col(&ec, "e", "ZPLAYHEAD"), col(&ec, "e", "ZHASBEENPLAYED"), col(&ec, "e", "ZLASTDATEPLAYED"));
    let sql = format!(
        "SELECT {feed}, p.ZTITLE, {guid}, {enc}, e.ZTITLE, COALESCE({head}, 0), COALESCE({played}, 0), {last}
         FROM ZMTEPISODE e LEFT JOIN ZMTPODCAST p ON p.Z_PK = e.ZPODCAST
         WHERE {played} = 1 OR {head} > 0",
        feed = col(&pc, "p", "ZFEEDURL"),
        guid = col(&ec, "e", "ZGUID"),
        enc = col(&ec, "e", "ZENCLOSUREURL"),
    );
    let eps = c
        .prepare(&sql)?
        .query_map([], |r| {
            Ok(SrcEp {
                show_url: txt(r, 0),
                show_title: txt(r, 1),
                guid: txt(r, 2),
                audio: txt(r, 3),
                title: txt(r, 4),
                pos: num(r, 5),
                played: num(r, 6) == 1.0,
                // (a date of Core Data: seconds since 2001; none = NULL)
                last: match r.get_ref(7) {
                    Ok(rusqlite::types::ValueRef::Null) | Err(_) => 0,
                    _ => ((num(r, 7) as i64) + APPLE_EPOCH) * 1000,
                },
                fav: false,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Export { app: "apple".into(), shows, eps })
}

/// Opens an export file: an SQLite database, or a zip file with one (the largest SQLite file inside is taken, unpacked next to `tmp`)
fn read_file(path: &Path, tmp: &Path) -> Result<Export> {
    let mut head = [0u8; 16];
    {
        use std::io::Read;
        let mut f = std::fs::File::open(path)?;
        let n = f.read(&mut head)?;
        anyhow::ensure!(n >= 4, "unknown");
    }
    if head.starts_with(b"PK\x03\x04") {
        let mut z = zip::ZipArchive::new(std::fs::File::open(path)?)?;
        let mut best: Option<(usize, u64)> = None;
        for i in 0..z.len() {
            use std::io::Read;
            let mut e = z.by_index(i)?;
            let mut h = [0u8; 16];
            if e.is_file() && e.read_exact(&mut h).is_ok() && &h == b"SQLite format 3\0" && best.is_none_or(|b| e.size() > b.1) {
                best = Some((i, e.size()));
            }
        }
        let Some((i, size)) = best else { bail!("unknown") };
        anyhow::ensure!(size < 2 << 30, "too large");
        let mut out = std::fs::File::create(tmp)?;
        std::io::copy(&mut z.by_index(i)?, &mut out)?;
        drop(out);
        let r = open_and_read(tmp);
        let _ = std::fs::remove_file(tmp);
        return r;
    }
    anyhow::ensure!(&head == b"SQLite format 3\0", "unknown");
    open_and_read(path)
}

fn open_and_read(path: &Path) -> Result<Export> {
    // (read only; a database another app still uses - Apple Podcasts on the Mac - is read with its write-ahead log)
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    read_db(&c)
}

/// The summary for the UI: { app, shows (subscribed there), newShows (of those: not subscribed here, with a feed address), eps (with
/// something heard), noUrls (true for Pocket Casts) }
fn summary(c: &Connection, e: &Export) -> Result<Value> {
    let here = subscribed_urls(c)?;
    let subs: Vec<&SrcShow> = e.shows.iter().filter(|s| s.subscribed).collect();
    let new = subs.iter().filter(|s| crate::feeds::is_web(&s.url) && !here.contains(&norm_url(&s.url))).count();
    Ok(json!({ "app": e.app, "shows": subs.len(), "newShows": new, "eps": e.eps.len(), "noUrls": e.app == "pocketcasts" }))
}

fn subscribed_urls(c: &Connection) -> Result<HashSet<String>> {
    let mut st = c.prepare("SELECT feed_url FROM shows WHERE subscribed=1")?;
    let v = st.query_map([], |r| r.get::<_, String>(0))?.flatten().map(|u| norm_url(&u)).collect();
    Ok(v)
}

/// The library of Apple Podcasts on this Mac, if there is one (None elsewhere)
pub fn apple_library() -> Option<std::path::PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let home = std::env::var_os("HOME")?;
    let p = std::path::PathBuf::from(home).join("Library/Group Containers/243LU875E5.groups.com.apple.podcasts/Documents/MTLibrary.sqlite");
    p.is_file().then_some(p)
}

/// Reads an export file and keeps it for `run` (see `read`)
async fn read_path(core: &Arc<Core>, path: std::path::PathBuf, temp: bool) -> Result<Value> {
    let tmp = core.data.join("import-unpacked.tmp");
    let p2 = path.clone();
    let res = tokio::task::spawn_blocking(move || read_file(&p2, &tmp)).await?;
    if temp {
        let _ = tokio::fs::remove_file(&path).await;
    }
    let e = match res {
        Ok(e) => e,
        Err(err) => return Ok(json!({ "error": if err.to_string() == "unknown" { "unknown" } else { "read" } })),
    };
    let e2 = e.clone();
    let s = core.db.read(move |c| summary(c, &e2)).await?;
    *lock(&PENDING) = Some(e);
    Ok(s)
}

/// Step 1 with the library of Apple Podcasts on this Mac (macOS may ask for the permission to read data of other apps)
pub async fn read_apple_library(core: &Arc<Core>) -> Result<Value> {
    match apple_library() {
        Some(p) => read_path(core, p, false).await,
        None => Ok(json!({ "error": "read" })),
    }
}

/// Step 1: lets the user choose the file and reads it. Returns the summary, { error } for a file that is no known export, null if the
/// dialog was cancelled.
pub async fn read(core: &Arc<Core>) -> Result<Value> {
    let Some(path) = crate::platform::pick_file(core, ("Podcast app export", &["db", "sqlite", "zip", "backup"])).await else {
        return Ok(Value::Null);
    };
    let temp = crate::platform::is_temp(core, &path);
    read_path(core, path, temp).await
}

/// Forgets a read export (dialog cancelled)
pub fn cancel() {
    *lock(&PENDING) = None;
}

/// The result of applying the history
#[derive(Debug, Default, PartialEq)]
pub struct Applied {
    pub found: usize,
    pub played: usize,
    pub positions: usize,
    pub favs: usize,
    pub missing: usize,
}

/// Step 2 (in the database): finds the episodes of the export here and applies what was heard
pub fn apply(c: &Connection, eps: &[SrcEp]) -> Result<Applied> {
    // podcasts here by feed address and by title (a title only if it is unique)
    let mut by_url: HashMap<String, i64> = HashMap::new();
    let mut by_title: HashMap<String, Option<i64>> = HashMap::new();
    {
        let mut st = c.prepare("SELECT id, feed_url, title FROM shows")?;
        let mut rs = st.query([])?;
        while let Some(r) = rs.next()? {
            let id: i64 = r.get(0)?;
            by_url.insert(norm_url(&r.get::<_, String>(1)?), id);
            by_title.entry(r.get::<_, String>(2)?.trim().to_lowercase()).and_modify(|v| *v = None).or_insert(Some(id));
        }
    }
    let mut out = Applied::default();
    let now = now_ms();
    for e in eps {
        let show = (!e.show_url.is_empty())
            .then(|| norm_url(&e.show_url))
            .and_then(|u| by_url.get(&u).copied())
            .or_else(|| by_title.get(&e.show_title.trim().to_lowercase()).copied().flatten());
        let mut id: Option<i64> = None;
        if let Some(s) = show
            && !e.guid.is_empty()
        {
            id = crate::db::one(c, "SELECT id FROM episodes WHERE show_id=? AND guid=?", params![s, e.guid])?;
        }
        if id.is_none() && !e.audio.is_empty() {
            id = crate::db::one(c, "SELECT id FROM episodes WHERE audio_url=? ORDER BY show_id=? DESC LIMIT 1", params![e.audio, show.unwrap_or(0)])?;
        }
        if id.is_none()
            && let Some(s) = show
            && !e.title.is_empty()
        {
            id = crate::db::one(c, "SELECT id FROM episodes WHERE show_id=? AND lower(trim(title))=lower(trim(?)) LIMIT 1", params![s, e.title])?;
        }
        let Some(id) = id else {
            out.missing += 1;
            continue;
        };
        out.found += 1;
        let (played, pos, saved, last): (i64, f64, i64, i64) = c.query_row(
            "SELECT played, position, saved, COALESCE(last_played, 0) FROM episodes WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let last_new = last.max(e.last.min(now));
        if e.played && played == 0 {
            crate::db::exec(c, "UPDATE episodes SET played=1, position=0, last_played=? WHERE id=?", params![if last_new > 0 { last_new } else { now }, id])?;
            out.played += 1;
        } else if !e.played && played == 0 && e.pos > pos + 5.0 {
            crate::db::exec(c, "UPDATE episodes SET position=?, last_played=? WHERE id=?", params![e.pos, if last_new > 0 { last_new } else { now }, id])?;
            out.positions += 1;
        } else if last_new > last {
            crate::db::exec(c, "UPDATE episodes SET last_played=? WHERE id=?", params![last_new, id])?;
        }
        if e.fav && saved == 0 {
            crate::db::exec(c, "UPDATE episodes SET saved=1, saved_at=? WHERE id=?", params![now, id])?;
            out.favs += 1;
        }
    }
    Ok(out)
}

/// Step 2: subscribes the podcasts subscribed in the other app (if `subscribe`; only those with a feed address, at most 500, four at a
/// time, progress as 'appimport:progress' { done, total }), then applies the history. Returns { subscribed, failed, found, played,
/// positions, favs, missing }.
pub async fn run(core: &Arc<Core>, subscribe: bool) -> Result<Value> {
    let Some(e) = lock(&PENDING).take() else { return Ok(Value::Null) };
    let (mut subscribed, mut failed) = (0, 0);
    if subscribe {
        let here = core.db.read(subscribed_urls).await?;
        let mut seen = HashSet::new();
        let urls: Vec<String> = e
            .shows
            .iter()
            .filter(|s| s.subscribed && crate::feeds::is_web(&s.url) && !here.contains(&norm_url(&s.url)) && seen.insert(norm_url(&s.url)))
            .map(|s| s.url.clone())
            .take(MAX_SUBSCRIBE)
            .collect();
        let total = urls.len();
        let sem = Arc::new(tokio::sync::Semaphore::new(4));
        let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let jobs = urls.into_iter().map(|u| {
            let (sem, done, core) = (sem.clone(), done.clone(), core.clone());
            async move {
                let _p = sem.acquire().await.ok();
                let r = crate::feeds::load_feed(&core, &u, true).await.is_ok();
                let n = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                core.emit("appimport:progress", json!({ "done": n, "total": total }));
                r
            }
        });
        for ok in futures_util::future::join_all(jobs).await {
            if ok { subscribed += 1 } else { failed += 1 }
        }
        if subscribed > 0 {
            core.data_changed("feeds");
        }
    }
    let eps = e.eps;
    let a = core.db.write(move |c| apply(c, &eps)).await?;
    core.data_changed("eps");
    Ok(json!({ "app": e.app, "subscribed": subscribed, "failed": failed, "found": a.found, "played": a.played, "positions": a.positions,
               "favs": a.favs, "missing": a.missing }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small AntennaPod export (its real table layout, shortened), a Pocket Casts one and an Apple Podcasts one
    fn antennapod() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE Feeds (id INTEGER PRIMARY KEY, title TEXT, custom_title TEXT, download_url TEXT, state INTEGER DEFAULT 0);
             CREATE TABLE FeedItems (id INTEGER PRIMARY KEY, title TEXT, read INTEGER, feed INTEGER, item_identifier TEXT);
             CREATE TABLE FeedMedia (id INTEGER PRIMARY KEY, position INTEGER, feeditem INTEGER, download_url TEXT, playback_completion_date INTEGER, last_played_time INTEGER);
             CREATE TABLE Favorites (id INTEGER PRIMARY KEY, feeditem INTEGER, feed INTEGER);
             INSERT INTO Feeds VALUES (1, 'Pod A', '', 'https://example.org/a.xml', 0), (2, 'Old', 'Renamed', 'https://example.org/old.xml', 1);
             INSERT INTO FeedItems VALUES (10, 'A1', 1, 1, 'a-1'), (11, 'A2', 0, 1, 'a-2'), (12, 'A3', 0, 1, 'a-3'), (13, 'A4', 0, 1, 'a-4');
             INSERT INTO FeedMedia VALUES (1, 0, 10, 'https://example.org/a1.mp3', 1700000000000, 1690000000000),
               (2, 61500, 11, 'https://example.org/a2.mp3', 0, 1700000500000), (3, 0, 12, 'https://example.org/a3.mp3', 0, 0),
               (4, 0, 13, 'https://example.org/a4.mp3', 0, 0);
             INSERT INTO Favorites VALUES (1, 12, 1);",
        )
        .unwrap();
        c
    }

    #[test]
    fn reads_antennapod() {
        let e = read_db(&antennapod()).unwrap();
        assert_eq!(e.app, "antennapod");
        assert_eq!(e.shows[1], SrcShow { url: "https://example.org/old.xml".into(), title: "Renamed".into(), subscribed: false });
        assert_eq!(e.eps.len(), 3, "the episode with nothing heard is left out");
        assert_eq!(e.eps[0], SrcEp { show_url: "https://example.org/a.xml".into(), show_title: "Pod A".into(), guid: "a-1".into(),
            audio: "https://example.org/a1.mp3".into(), title: "A1".into(), pos: 0.0, played: true, last: 1700000000000, fav: false });
        assert_eq!((e.eps[1].pos, e.eps[1].played, e.eps[1].last), (61.5, false, 1700000500000));
        assert!(e.eps[2].fav);
    }

    #[test]
    fn reads_pocketcasts_and_apple() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE podcasts (uuid TEXT PRIMARY KEY, title TEXT, subscribed INTEGER);
             CREATE TABLE podcast_episodes (uuid TEXT PRIMARY KEY, title TEXT, download_url TEXT, played_up_to REAL, playing_status INTEGER,
               podcast_id TEXT, starred INTEGER, last_playback_interaction_date INTEGER);
             INSERT INTO podcasts VALUES ('p1', 'Pod B', 1);
             INSERT INTO podcast_episodes VALUES ('e1', 'B1', 'https://example.org/b1.mp3', 120.5, 2, 'p1', 0, 1700000000000),
               ('e2', 'B2', 'https://example.org/b2.mp3', 0, 3, 'p1', 1, NULL), ('e3', 'B3', 'https://example.org/b3.mp3', 0, 1, 'p1', 0, NULL);",
        )
        .unwrap();
        let e = read_db(&c).unwrap();
        assert_eq!((e.app.as_str(), e.shows.len(), e.eps.len()), ("pocketcasts", 1, 2));
        assert_eq!((e.eps[0].pos, e.eps[0].played, e.eps[0].show_title.as_str()), (120.5, false, "Pod B"));
        assert!(e.eps[1].played && e.eps[1].fav);

        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE ZMTPODCAST (Z_PK INTEGER PRIMARY KEY, ZTITLE TEXT, ZFEEDURL TEXT, ZSUBSCRIBED INTEGER);
             CREATE TABLE ZMTEPISODE (Z_PK INTEGER PRIMARY KEY, ZPODCAST INTEGER, ZTITLE TEXT, ZGUID TEXT, ZENCLOSUREURL TEXT, ZPLAYHEAD REAL,
               ZHASBEENPLAYED INTEGER, ZLASTDATEPLAYED TIMESTAMP);
             INSERT INTO ZMTPODCAST VALUES (1, 'Pod C', 'https://example.org/c.xml', 1);
             INSERT INTO ZMTEPISODE VALUES (1, 1, 'C1', 'c-1', 'https://example.org/c1.mp3', 0, 1, 700000000), (2, 1, 'C2', 'c-2', '', 33, 0, NULL);",
        )
        .unwrap();
        let e = read_db(&c).unwrap();
        assert_eq!((e.app.as_str(), e.eps.len()), ("apple", 2));
        assert_eq!(e.eps[0].last, (700000000 + APPLE_EPOCH) * 1000);
        assert_eq!((e.eps[1].pos, e.eps[1].last), (33.0, 0));
        assert!(read_db(&Connection::open_in_memory().unwrap()).is_err());
    }

    #[test]
    fn applies_the_history() {
        let dir = std::env::temp_dir().join(format!("podcasts-appimport-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = crate::db::Db::open(&dir.join("t.db")).unwrap();
        d.w(history_body).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn history_body(c: &Connection) -> Result<()> {
        c.execute_batch(
            "INSERT INTO shows(id, feed_url, title, subscribed, added_at) VALUES (1, 'https://example.org/a.xml', 'Pod A', 1, 0), (2, 'https://example.org/b.xml', 'Pod B', 1, 0);
             INSERT INTO episodes(id, show_id, guid, title, audio_url) VALUES (1, 1, 'a-1', 'A1', 'https://example.org/a1.mp3'),
               (2, 1, 'a-2', 'A2', 'https://example.org/a2.mp3'), (3, 1, 'a-3', 'A3', 'https://example.org/a3.mp3'),
               (4, 2, 'x', 'B1', 'https://cdn.example.org/other.mp3');
             UPDATE episodes SET position=100 WHERE id=2;",
        )
        ?;
        let mut eps = read_db(&antennapod())?.eps;
        // (an episode of Pocket Casts: found by podcast title and episode title; one that is not here)
        eps.push(SrcEp { show_title: "pod b".into(), title: "B1".into(), pos: 50.0, ..Default::default() });
        eps.push(SrcEp { show_title: "Nope".into(), title: "Z".into(), played: true, ..Default::default() });
        let a = apply(c, &eps)?;
        assert_eq!(a, Applied { found: 4, played: 1, positions: 1, favs: 1, missing: 1 });
        let st: Vec<(i64, f64, i64)> = c
            .prepare("SELECT played, position, saved FROM episodes ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .flatten()
            .collect();
        // (A2: the position here is later than the one there and stays)
        assert_eq!(st, [(1, 0.0, 0), (0, 100.0, 0), (0, 0.0, 1), (0, 50.0, 0)]);
        assert_eq!(c.query_row("SELECT last_played FROM episodes WHERE id=1", [], |r| r.get::<_, i64>(0)).unwrap(), 1700000000000);
        Ok(())
    }
}
