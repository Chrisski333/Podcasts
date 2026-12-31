//! Reminders 'Listen later' (since 3.5.5): the user picks a time for an episode (in an hour, this evening, tomorrow morning, at the
//! weekend or a time of their own); at that time the UI shows a notification and a bar with 'Play' and 'Later' (event 'reminder:due').
//!
//! - One reminder per episode (table reminders; setting a new time replaces the old one), kept per device - a synchronised reminder would
//!   ring on every device at once.
//! - Checked every minute while the program runs (on the desktop also in the tray). A reminder whose time passed while the program was
//!   closed rings at the next start, so none is lost; it is removed when it has rung.
//! - The UI keeps the list of all reminders (remind:list, read again after changes of the episodes) for its menus and the view 'Saved'.

use crate::core::{Core, now_ms};
use crate::db::{exec, rows};
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::sync::Arc;

/// Sets the reminder of an episode to the time `at` (ms; must be in the future, at most a year ahead)
pub async fn set(core: &Arc<Core>, id: i64, at: i64) -> Result<Value> {
    let now = now_ms();
    if at <= now || at > now + 366 * 86_400_000 {
        return Err(anyhow!("time out of range"));
    }
    core.db
        .write(move |c| exec(c, "INSERT INTO reminders(episode_id, at, created_at) VALUES(?1, ?2, ?3) ON CONFLICT(episode_id) DO UPDATE SET at=?2", rusqlite::params![id, at, now]))
        .await?;
    core.data_changed("eps");
    Ok(json!({ "at": at }))
}

/// Removes the reminder of an episode
pub async fn clear(core: &Arc<Core>, id: i64) -> Result<Value> {
    core.db.write(move |c| exec(c, "DELETE FROM reminders WHERE episode_id=?", [id])).await?;
    core.data_changed("eps");
    Ok(Value::Null)
}

/// All reminders that have not rung yet, the next one first: [{ id, at, title, show_title, image }]
pub async fn list(core: &Arc<Core>) -> Result<Value> {
    let v = core
        .db
        .read(|c| {
            rows(
                c,
                "SELECT e.id, r.at, e.title, s.title AS show_title, COALESCE(e.image_url, s.image_url) AS image FROM reminders r
                 JOIN episodes e ON e.id = r.episode_id JOIN shows s ON s.id = e.show_id ORDER BY r.at",
                [],
            )
        })
        .await?;
    Ok(json!(v))
}

/// Called every minute: the reminders whose time has come go to the UI (one event for all of them) and are removed
pub async fn tick(core: &Arc<Core>) {
    let now = now_ms();
    let due = core
        .db
        .read(move |c| {
            rows(
                c,
                "SELECT e.id, r.at, e.title, s.title AS show_title FROM reminders r JOIN episodes e ON e.id = r.episode_id
                 JOIN shows s ON s.id = e.show_id WHERE r.at <= ? ORDER BY r.at",
                [now],
            )
        })
        .await
        .unwrap_or_default();
    if due.is_empty() {
        return;
    }
    let ids: Vec<i64> = due.iter().map(|r| crate::db::i(r, "id")).collect();
    let _ = core
        .db
        .write(move |c| {
            for id in &ids {
                exec(c, "DELETE FROM reminders WHERE episode_id=? AND at <= ?", rusqlite::params![id, now])?;
            }
            Ok(())
        })
        .await;
    core.emit("reminder:due", json!(due));
    core.data_changed("eps");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_and_queries() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE shows(id INTEGER PRIMARY KEY, title TEXT, image_url TEXT);
             CREATE TABLE episodes(id INTEGER PRIMARY KEY, show_id INTEGER, title TEXT, image_url TEXT);
             CREATE TABLE reminders(episode_id INTEGER PRIMARY KEY, at INTEGER NOT NULL, created_at INTEGER NOT NULL);
             INSERT INTO shows VALUES(1, 'Show', NULL); INSERT INTO episodes VALUES(5, 1, 'Ep', NULL), (6, 1, 'Ep 2', NULL);",
        )
        .unwrap();
        let ins = "INSERT INTO reminders(episode_id, at, created_at) VALUES(?1, ?2, ?3) ON CONFLICT(episode_id) DO UPDATE SET at=?2";
        exec(&c, ins, rusqlite::params![5, 1000, 1]).unwrap();
        exec(&c, ins, rusqlite::params![5, 3000, 2]).unwrap();
        exec(&c, ins, rusqlite::params![6, 2000, 2]).unwrap();
        let all = rows(&c, "SELECT episode_id, at FROM reminders ORDER BY at", []).unwrap();
        assert_eq!(all.len(), 2, "one reminder per episode");
        assert_eq!((crate::db::i(&all[0], "episode_id"), crate::db::i(&all[1], "at")), (6, 3000));
    }
}
