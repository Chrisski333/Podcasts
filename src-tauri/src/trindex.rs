//! Search index of the transcripts: every transcript that is read (opened by the user, or loaded in the background) is put into the
//! full-text table tr_fts, one row per section (text, episode, start time). The search finds episodes by words spoken in them and shows
//! the place with its time, from which a click plays.
//!
//! Loading in the background (setting 'trIndex', on by default): every minute up to INDEX_PER_TICK transcripts of episodes of the
//! subscribed podcasts that appeared in the last INDEX_DAYS days are loaded, newest first, with a short pause between them - not over
//! metered connections (mobile, tethering). Transcripts that cannot be loaded are tried again after a week (tr_indexed.ok = 0).
//! Episodes that no longer exist are removed from the index at the start (see cleanup).

use crate::core::{Core, now_ms};
use crate::db::{exec, one};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Transcripts loaded per minute in the background
const INDEX_PER_TICK: i64 = 10;
/// Only episodes of this many days are loaded in the background (older ones are indexed when their transcript is opened)
const INDEX_DAYS: i64 = 365;
/// A transcript that could not be loaded is tried again after this many days
const RETRY_DAYS: i64 = 7;
const DAY: i64 = 86_400_000;

/// Set while a round of the background loading runs (a round can take longer than the minute between two rounds)
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Search expression of FTS5 for a search text: every word must occur, as the start of a word ('pod' finds 'Podcast'); words are quoted,
/// so that the operators of FTS5 (AND, OR, NEAR, *, ", ...) in the text have no effect. None if the text has no word.
pub fn fts_query(q: &str) -> Option<String> {
    let words: Vec<String> = q
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(12)
        .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// Puts the transcript of an episode (in the form of extras::transcript) into the index, replacing what was there
pub fn store_sync(c: &Connection, id: i64, tr: &Value) -> anyhow::Result<()> {
    let tx = c.unchecked_transaction()?;
    exec(&tx, "DELETE FROM tr_fts WHERE ep_id=?", [id])?;
    {
        let mut ins = tx.prepare_cached("INSERT INTO tr_fts(text, ep_id, start) VALUES(?,?,?)")?;
        for s in tr["segments"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
            let text = s["text"].as_str().unwrap_or("");
            if !text.is_empty() {
                ins.execute(params![text, id, s["start"].as_f64()])?;
            }
        }
    }
    exec(&tx, "INSERT OR REPLACE INTO tr_indexed(ep_id, at, ok) VALUES(?,?,1)", params![id, now_ms()])?;
    tx.commit()?;
    Ok(())
}

/// See store_sync (only if the episode is not in the index yet - an opened transcript is read again from the cache every time)
pub async fn store(core: &Arc<Core>, id: i64, tr: &Value) {
    let tr = tr.clone();
    let _ = core
        .db
        .write(move |c| {
            if one::<i64, _>(c, "SELECT ok FROM tr_indexed WHERE ep_id=?", [id])? == Some(1) {
                return Ok(());
            }
            store_sync(c, id, &tr)
        })
        .await;
}

/// One round of the background loading (see the top of this file); called every minute
pub async fn tick(core: &Arc<Core>) {
    if !core.set().b("trIndex") || RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    if crate::netkind::connection_kind().await != "metered" {
        let now = now_ms();
        let ids = core
            .db
            .read(move |c| {
                crate::db::col::<i64, _>(
                    c,
                    "SELECT e.id FROM episodes e JOIN shows s ON s.id = e.show_id
                     WHERE s.subscribed = 1 AND e.transcripts IS NOT NULL AND e.transcripts NOT IN ('', '[]') AND e.pub_date > ?
                       AND NOT EXISTS (SELECT 1 FROM tr_indexed t WHERE t.ep_id = e.id AND (t.ok = 1 OR t.at > ?))
                     ORDER BY e.pub_date DESC LIMIT ?",
                    params![now - INDEX_DAYS * DAY, now - RETRY_DAYS * DAY, INDEX_PER_TICK],
                )
            })
            .await
            .unwrap_or_default();
        for id in ids {
            if !core.set().b("trIndex") {
                break;
            }
            let v = crate::extras::load_transcript(core, id, false).await;
            let _ = core
                .db
                .write(move |c| {
                    if v.is_null() {
                        exec(c, "INSERT OR REPLACE INTO tr_indexed(ep_id, at, ok) VALUES(?,?,0)", params![id, now_ms()]).map(|_| ())
                    } else {
                        store_sync(c, id, &v)
                    }
                })
                .await;
            tokio::time::sleep(Duration::from_millis(1500)).await;
        }
    }
    RUNNING.store(false, Ordering::SeqCst);
}

/// State of the index for the UI: episodes in the index, episodes of the subscriptions whose transcripts are still to be loaded
pub fn status(c: &Connection) -> anyhow::Result<Value> {
    let now = now_ms();
    let indexed: i64 = one(c, "SELECT COUNT(*) FROM tr_indexed WHERE ok = 1", [])?.unwrap_or(0);
    let pending: i64 = one(
        c,
        "SELECT COUNT(*) FROM episodes e JOIN shows s ON s.id = e.show_id
         WHERE s.subscribed = 1 AND e.transcripts IS NOT NULL AND e.transcripts NOT IN ('', '[]') AND e.pub_date > ?
           AND NOT EXISTS (SELECT 1 FROM tr_indexed t WHERE t.ep_id = e.id)",
        [now - INDEX_DAYS * DAY],
    )?
    .unwrap_or(0);
    Ok(json!({ "indexed": indexed, "pending": pending }))
}

/// Removes episodes that no longer exist from the index (at the start)
pub fn cleanup(c: &Connection) -> anyhow::Result<()> {
    exec(c, "DELETE FROM tr_fts WHERE ep_id NOT IN (SELECT id FROM episodes)", [])?;
    exec(c, "DELETE FROM tr_indexed WHERE ep_id NOT IN (SELECT id FROM episodes)", [])?;
    Ok(())
}

/// SQL of the best hit of the transcript search in an episode e (for the column tr_hit of the episode lists): '<start>\u{1f}<snippet>',
/// in the snippet the found words between \u{2} and \u{3} (the UI marks them; never HTML). One parameter: the FTS5 expression.
pub const HIT_SQL: &str = "(SELECT COALESCE(start, '') || char(31) || snippet(tr_fts, 0, char(2), char(3), '…', 14) FROM tr_fts
   WHERE tr_fts MATCH ? AND ep_id = e.id ORDER BY rank LIMIT 1) AS tr_hit";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_and_index() {
        assert_eq!(fts_query("Müller \"OR\" pod*"), Some("\"Müller\"* \"OR\"* \"pod\"*".into()));
        assert_eq!(fts_query(" - "), None);
        let dir = std::env::temp_dir().join(format!("podcasts-trindex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::Db::open(&dir.join("t.db")).unwrap();
        db.w(|c| {
            exec(c, "INSERT INTO shows(id, feed_url, title, subscribed) VALUES(1, 'https://x/feed', 'Show', 1)", [])?;
            exec(c, "INSERT INTO episodes(id, show_id, guid, title, audio_url) VALUES(7, 1, 'g', 'Ep', 'https://x/a.mp3')", [])?;
            let tr = json!({ "segments": [{ "start": 12.5, "text": "Heute geht es um den Gärtner Müller" }, { "start": 40.0, "text": "Ende" }] });
            store_sync(c, 7, &tr)?;
            // accents and case do not matter, the start of a word is enough
            let q = fts_query("gartner mull").unwrap();
            let hit: String = one(c, &format!("SELECT {HIT_SQL} FROM episodes e WHERE e.id = 7"), [q])?.unwrap();
            let (start, snip) = hit.split_once('\u{1f}').unwrap();
            assert_eq!(start.parse::<f64>().unwrap(), 12.5);
            assert!(snip.contains("\u{2}Gärtner\u{3}"));
            assert_eq!(status(c)?["indexed"], 1);
            exec(c, "DELETE FROM episodes WHERE id = 7", [])?;
            cleanup(c)?;
            assert_eq!(one::<i64, _>(c, "SELECT COUNT(*) FROM tr_fts", [])?, Some(0));
            Ok(())
        })
        .unwrap();
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
