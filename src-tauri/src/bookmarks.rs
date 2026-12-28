//! Bookmarks: marked places in episodes with an optional note (table 'bookmarks', see db.rs).
//!
//! A bookmark is set in the player (button or key B) at the current position; the note can be written at once or later. The view
//! 'Bookmarks' lists all of them (newest first, searchable), the panel of the episode and the episode details list those of one episode;
//! a click plays the episode from that place.
//!
//! Synchronisation across devices (see sync.rs): every bookmark has a uid and the time of its last change (ts). In the sync file they are
//! 'marks': [[uid, show index, guid, at, note, ts, deleted]]; per uid the newest version wins. A deleted bookmark stays as a marker
//! (deleted = 1, empty note) so that the deletion reaches the other devices; markers older than 90 days are removed by cleaner.rs.

use crate::core::now_ms;
use crate::db::{exec, i, one, row, rows, s};
use anyhow::{Result, bail};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// Longest note (characters)
pub const NOTE_MAX: usize = 2000;

/// Columns of a bookmark for the UI, with its episode and show
const COLS: &str = "b.id, b.uid, b.episode_id, b.at, b.note, b.created_at, b.ts, e.title AS ep_title, e.duration, e.image_url, e.show_id,
  s.title AS show_title, s.image_url AS show_image";

fn new_uid() -> String {
    hex::encode(rand::random::<[u8; 12]>())
}

/// Notes a local change for the synchronisation (it writes its file a few seconds later, see sync.rs)
fn touch(c: &Connection) -> Result<()> {
    exec(c, "UPDATE sync_meta SET v=? WHERE k='dirty'", [now_ms()])?;
    Ok(())
}

fn clean_note(note: &str) -> String {
    note.trim().chars().take(NOTE_MAX).collect()
}

/// Sets a bookmark in an episode at `at` seconds and returns it
pub fn add(c: &Connection, ep: i64, at: f64, note: &str) -> Result<Value> {
    if one::<i64, _>(c, "SELECT id FROM episodes WHERE id=?", [ep])?.is_none() {
        bail!("episode not found");
    }
    let now = now_ms();
    let at = if at.is_finite() { at.max(0.0) } else { 0.0 };
    exec(
        c,
        "INSERT INTO bookmarks(uid, episode_id, at, note, created_at, ts) VALUES(?, ?, ?, ?, ?, ?)",
        params![new_uid(), ep, at, clean_note(note), now, now],
    )?;
    let id = c.last_insert_rowid();
    touch(c)?;
    get(c, id)
}

/// One bookmark (with episode and show) or null
pub fn get(c: &Connection, id: i64) -> Result<Value> {
    Ok(row(c, &format!("SELECT {COLS} FROM bookmarks b JOIN episodes e ON e.id=b.episode_id JOIN shows s ON s.id=e.show_id WHERE b.id=? AND b.deleted=0"), [id])?
        .unwrap_or(Value::Null))
}

/// Changes the note of a bookmark
pub fn set_note(c: &Connection, id: i64, note: &str) -> Result<()> {
    exec(c, "UPDATE bookmarks SET note=?, ts=? WHERE id=? AND deleted=0", params![clean_note(note), now_ms(), id])?;
    touch(c)
}

/// Deletes a bookmark (kept as a marker for the synchronisation, see the top of this file)
pub fn remove(c: &Connection, id: i64) -> Result<()> {
    exec(c, "UPDATE bookmarks SET deleted=1, note='', ts=? WHERE id=?", params![now_ms(), id])?;
    touch(c)
}

/// The bookmarks of one episode, in the order of their place
pub fn of_episode(c: &Connection, ep: i64) -> Result<Vec<Value>> {
    rows(
        c,
        &format!("SELECT {COLS} FROM bookmarks b JOIN episodes e ON e.id=b.episode_id JOIN shows s ON s.id=e.show_id WHERE b.episode_id=? AND b.deleted=0 ORDER BY b.at"),
        [ep],
    )
}

/// All bookmarks, newest first; q = search text in the note, the episode title and the podcast name
pub fn list(c: &Connection, q: &str) -> Result<Vec<Value>> {
    let q = q.trim();
    let base = format!("SELECT {COLS} FROM bookmarks b JOIN episodes e ON e.id=b.episode_id JOIN shows s ON s.id=e.show_id WHERE b.deleted=0");
    if q.is_empty() {
        return rows(c, &format!("{base} ORDER BY b.created_at DESC LIMIT 2000"), []);
    }
    let like = format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    rows(
        c,
        &format!("{base} AND (b.note LIKE ?1 ESCAPE '\\' OR e.title LIKE ?1 ESCAPE '\\' OR s.title LIKE ?1 ESCAPE '\\') ORDER BY b.created_at DESC LIMIT 2000"),
        [like],
    )
}

/// Number of bookmarks (for the navigation)
pub fn count(c: &Connection) -> Result<i64> {
    Ok(one(c, "SELECT COUNT(*) FROM bookmarks WHERE deleted=0", [])?.unwrap_or(0))
}

/* ---------- Synchronisation ---------- */

/// The bookmarks for the own sync file: [[uid, show index, guid, at, note, ts, deleted]]; `ix` gives the index of a show in the file
pub fn snapshot(c: &Connection, ix: &dyn Fn(i64) -> Option<usize>) -> Result<Vec<Value>> {
    Ok(rows(c, "SELECT b.uid, b.at, b.note, b.ts, b.deleted, e.show_id, e.guid FROM bookmarks b JOIN episodes e ON e.id=b.episode_id ORDER BY b.id", [])?
        .iter()
        .filter_map(|b| {
            Some(json!([s(b, "uid"), ix(i(b, "show_id"))?, s(b, "guid"), (b["at"].as_f64().unwrap_or(0.0) * 10.0).round() / 10.0, s(b, "note"),
                i(b, "ts"), i(b, "deleted")]))
        })
        .collect())
}

/// Finds the local episode of a show by guid (see merge)
pub type EpOf<'a> = &'a dyn Fn(&Connection, i64, &str) -> Result<Option<i64>>;

/// Is `u` a valid uid of a bookmark?
fn uid_ok(u: &str) -> bool {
    (8..=64).contains(&u.len()) && u.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Takes over the bookmarks of the other devices: per uid the newest version wins. `ids` gives the local show of a show index of the file
/// of each document; `ep_of` finds the local episode of a show by guid. Shows whose episode is not known here yet are added to `missing`
/// (the bookmark is taken over once their podcast was updated). Returns whether anything changed.
pub fn merge(
    c: &Connection,
    docs: &[Value],
    ids: &[Vec<Option<i64>>],
    ep_of: EpOf,
    missing: &mut HashSet<i64>,
) -> Result<bool> {
    // newest remote version per uid: (doc index, mark)
    let mut best: HashMap<String, (usize, Value)> = HashMap::new();
    for (di, doc) in docs.iter().enumerate() {
        for m in doc["marks"].as_array().into_iter().flatten() {
            let Some(uid) = m[0].as_str().filter(|u| uid_ok(u)) else { continue };
            let ts = m[5].as_i64().unwrap_or(0);
            if ts <= 0 {
                continue;
            }
            if best.get(uid).is_none_or(|(_, o)| ts > o[5].as_i64().unwrap_or(0)) {
                best.insert(uid.to_string(), (di, m.clone()));
            }
        }
    }
    let mut changed = false;
    for (uid, (di, m)) in best {
        let ts = m[5].as_i64().unwrap_or(0);
        let local = row(c, "SELECT id, ts FROM bookmarks WHERE uid=?", [&uid])?;
        if local.as_ref().is_some_and(|l| i(l, "ts") >= ts) {
            continue;
        }
        let deleted = m[6].as_i64().unwrap_or(0) != 0;
        let note: String = clean_note(m[4].as_str().unwrap_or(""));
        let at = m[3].as_f64().filter(|x| x.is_finite()).unwrap_or(0.0).max(0.0);
        match local {
            Some(l) if deleted => {
                exec(c, "UPDATE bookmarks SET deleted=1, note='', ts=? WHERE id=?", params![ts, i(&l, "id")])?;
                changed = true;
            }
            Some(l) => {
                exec(c, "UPDATE bookmarks SET deleted=0, note=?, at=?, ts=? WHERE id=?", params![note, at, ts, i(&l, "id")])?;
                changed = true;
            }
            None => {
                // a new bookmark (a deleted one that was never here is not needed)
                if deleted {
                    continue;
                }
                let Some(Some(sid)) = ids.get(di).and_then(|v| v.get(m[1].as_u64().unwrap_or(u64::MAX) as usize)).copied() else { continue };
                let guid = m[2].as_str().unwrap_or("");
                match ep_of(c, sid, guid)? {
                    Some(ep) => {
                        exec(
                            c,
                            "INSERT INTO bookmarks(uid, episode_id, at, note, created_at, ts) VALUES(?, ?, ?, ?, ?, ?)",
                            params![uid, ep, at, note, ts, ts],
                        )?;
                        changed = true;
                    }
                    None => {
                        missing.insert(sid);
                    }
                }
            }
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A new database in its own temporary folder with one show and one episode
    fn db(name: &str) -> Arc<crate::db::Db> {
        let dir = std::env::temp_dir().join(format!("podcasts-bm-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = crate::db::Db::open(&dir.join("t.db")).unwrap();
        d.w(|c| {
            exec(c, "INSERT INTO shows(id, feed_url, title) VALUES(1, 'https://x/feed', 'Show')", [])?;
            exec(c, "INSERT INTO episodes(id, show_id, guid, title, audio_url) VALUES(10, 1, 'g1', 'Ep', 'https://x/1.mp3')", [])?;
            Ok(())
        })
        .unwrap();
        d
    }

    #[test]
    fn add_list_delete() {
        db("a").w(|c| {
            let b = add(c, 10, 61.5, "  great quote ")?;
            assert_eq!(b["note"], "great quote");
            assert_eq!(b["show_title"], "Show");
            assert_eq!(of_episode(c, 10)?.len(), 1);
            assert_eq!(list(c, "quote")?.len(), 1);
            assert_eq!(list(c, "Show")?.len(), 1);
            assert_eq!(list(c, "nothing")?.len(), 0);
            let id = b["id"].as_i64().unwrap();
            set_note(c, id, "changed")?;
            assert_eq!(get(c, id)?["note"], "changed");
            remove(c, id)?;
            assert_eq!(count(c)?, 0);
            assert!(add(c, 99, 1.0, "").is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn sync_merge() {
        let (a, b) = (db("s1"), db("s2"));
        let snap = |d: &Arc<crate::db::Db>| d.r(|c| Ok(json!({ "marks": snapshot(c, &|sid| (sid == 1).then_some(0))? }))).unwrap();
        let ep_of = |c: &Connection, sid: i64, guid: &str| one::<i64, _>(c, "SELECT id FROM episodes WHERE show_id=? AND guid=?", params![sid, guid]);
        let ids = vec![vec![Some(1)]];
        let mut missing = HashSet::new();
        let m = a.w(|c| add(c, 10, 30.0, "from A")).unwrap();
        // B takes over the bookmark of A; taking it over again changes nothing
        let doc = snap(&a);
        b.w(|c| {
            assert!(merge(c, std::slice::from_ref(&doc), &ids, &ep_of, &mut missing)?);
            assert_eq!(list(c, "")?[0]["note"], "from A");
            assert!(!merge(c, std::slice::from_ref(&doc), &ids, &ep_of, &mut missing)?);
            Ok(())
        })
        .unwrap();
        // A deletes it later -> deleted on B as well
        std::thread::sleep(std::time::Duration::from_millis(5));
        a.w(|c| remove(c, m["id"].as_i64().unwrap())).unwrap();
        let doc = snap(&a);
        b.w(|c| {
            assert!(merge(c, std::slice::from_ref(&doc), &ids, &ep_of, &mut missing)?);
            assert_eq!(count(c)?, 0);
            // an unknown episode marks its show as missing
            let doc = json!({ "marks": [["0123456789abcdef", 0, "unknown", 5.0, "x", 99, 0]] });
            assert!(!merge(c, &[doc], &ids, &ep_of, &mut missing)?);
            Ok(())
        })
        .unwrap();
        assert!(missing.contains(&1));
    }
}
