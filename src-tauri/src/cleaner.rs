//! Clean-up work of the start, done some seconds after the first view is on screen, in small steps with pauses in between, so that it
//! can neither delay the opening of the window nor make the UI stutter:
//!   - leftover partial downloads (.part files in the download folders and their podcast sub folders) - only files older than the start of
//!     the program, so that downloads that began in the meantime are never touched
//!   - chapter and transcript files of the cache that are older than its time limit (see extras.rs)
//!   - long-unused preview shows: not subscribed, without saved/played/downloaded/queued episodes or episodes in playlists, not updated for
//!     an hour; with the synchronisation across devices on, unsubscribed shows are kept (their row records the unsubscription for the other
//!     devices)

use crate::core::{Core, now_ms};
use crate::db::{col, exec};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

/// Deletes the .part files older than `before` (ms since 1970) in a folder and its direct sub folders; returns their number
fn delete_parts(dir: &Path, before: i64) -> usize {
    let mut n = 0;
    let mut del = |f: PathBuf| {
        let old = std::fs::metadata(&f)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .is_some_and(|d| (d.as_millis() as i64) < before);
        if old && std::fs::remove_file(&f).is_ok() {
            n += 1;
        }
    };
    let is_part = |p: &Path| p.extension().is_some_and(|e| e == "part");
    let Ok(list) = std::fs::read_dir(dir) else { return 0 };
    for f in list.flatten() {
        let p = f.path();
        if p.is_dir() {
            if let Ok(sub) = std::fs::read_dir(&p) {
                for g in sub.flatten() {
                    if is_part(&g.path()) {
                        del(g.path());
                    }
                }
            }
        } else if is_part(&p) {
            del(p);
        }
    }
    n
}

/// Runs the clean-up (see the top of this file)
pub async fn run(core: &Arc<Core>) {
    let started = core.started;
    let mut dirs = vec![core.dl_default.clone()];
    let chosen = core.set().s("downloadDir");
    if !chosen.is_empty() && Path::new(&chosen) != core.dl_default {
        dirs.push(PathBuf::from(chosen));
    }
    let _ = tokio::task::spawn_blocking(move || dirs.iter().map(|d| delete_parts(d, started)).sum::<usize>()).await;
    crate::extras::cleanup(core).await;
    let _ = core.db.write(crate::trindex::cleanup).await;
    // markers of deleted bookmarks older than 90 days (by then every device has taken over the deletion)
    let _ = core.db.write(|c| exec(c, "DELETE FROM bookmarks WHERE deleted=1 AND ts < ?", [now_ms() - 90 * 86_400_000])).await;
    let sync_on = core.sync.active(core);
    // (first the candidates are read - reading never blocks -, then they are deleted in small transactions with a pause in between)
    let ids = core
        .db
        .read(move |c| {
            col::<i64, _>(
                c,
                "SELECT id FROM shows WHERE subscribed=0 AND NOT EXISTS (SELECT 1 FROM episodes e WHERE e.show_id=shows.id AND
                   (e.saved=1 OR e.dl_state IS NOT NULL OR e.position>0 OR e.played=1 OR e.id IN (SELECT episode_id FROM queue)
                    OR e.id IN (SELECT episode_id FROM playlist_items) OR e.id IN (SELECT episode_id FROM bookmarks WHERE deleted=0)))
                 AND last_refresh < ? AND (sub_ts = 0 OR ? = 0)",
                rusqlite::params![now_ms() - 3_600_000, sync_on as i64],
            )
        })
        .await
        .unwrap_or_default();
    // (a show is deleted episode by episode in portions of 300 - a preview of a podcast with thousands of episodes would otherwise hold the
    // database for a long time; its fingerprint is cleared first, so that subscribing it in the meantime reads the feed completely again)
    for id in ids {
        let ok = core.db.write(move |c| exec(c, "UPDATE shows SET feed_hash=NULL WHERE id=? AND subscribed=0", [id])).await.unwrap_or(0);
        if ok == 0 {
            continue;
        }
        loop {
            let n = core
                .db
                .write(move |c| {
                    exec(
                        c,
                        "DELETE FROM episodes WHERE id IN (SELECT e.id FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.show_id=? AND s.subscribed=0
                           AND e.saved=0 AND e.dl_state IS NULL AND e.position=0 AND e.played=0
                           AND NOT EXISTS (SELECT 1 FROM bookmarks b WHERE b.episode_id = e.id AND b.deleted = 0) LIMIT 300)",
                        [id],
                    )
                })
                .await
                .unwrap_or(0);
            if n == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let _ = core
            .db
            .write(move |c| exec(c, "DELETE FROM shows WHERE id=? AND subscribed=0 AND NOT EXISTS (SELECT 1 FROM episodes WHERE show_id=shows.id)", [id]))
            .await;
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parts() {
        let d = std::env::temp_dir().join(format!("podcasts-clean-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Show")).unwrap();
        std::fs::write(d.join("a.part"), b"x").unwrap();
        std::fs::write(d.join("Show/b.part"), b"x").unwrap();
        std::fs::write(d.join("Show/c.mp3"), b"x").unwrap();
        // files written before 'now + 1 s' are old enough
        assert_eq!(super::delete_parts(&d, crate::core::now_ms() + 1000), 2);
        assert!(d.join("Show/c.mp3").exists());
        // newer files are kept
        std::fs::write(d.join("d.part"), b"x").unwrap();
        assert_eq!(super::delete_parts(&d, 0), 0);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
