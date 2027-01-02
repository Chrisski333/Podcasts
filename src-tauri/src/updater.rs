//! Updating of the subscribed podcasts: a single show or all of them (at most 6 feeds at a time), with progress for the UI, the automatic
//! update in the chosen interval, automatic downloads of new episodes and the notification of new episodes.
//!
//! Loading and writing a feed happens off the UI: the network work is asynchronous, parsing runs on a blocking thread and the database
//! writes take only the short time of one transaction per feed - so the program never stutters while podcasts are updated.

use crate::core::{lock, now_ms, Core};
use crate::db::{self, rows};
use crate::feeds;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, Semaphore};

/// State of the full update
#[derive(Default)]
pub struct Updater {
    /// A full update is running; a second one waits for it (done is notified at its end) instead of running again - so that e.g. pull to
    /// refresh during the update at startup keeps its arrow turning until that update is finished
    running: AtomicBool,
    done: Notify,
}

/// Updates one show; new episodes of shows with automatic downloads are downloaded (at most 3), new episodes of shows with 'Put new
/// episodes in Up next' go there (see auto_queue), new episodes of subscribed shows with notifications on are collected for the
/// notification - only episodes published in the last 7 days, so that a podcast that republishes its archive or moves to a new address
/// does not flood the notifications or 'Up next'.
pub async fn refresh(core: &Arc<Core>, id: i64, force: bool) -> anyhow::Result<Vec<i64>> {
    let live_before = live_ids(core, id).await;
    let (ids, auto) = feeds::refresh_show(core, id, force).await?;
    notify_live(core, id, &live_before).await;
    // (the release rhythm follows every update of the feed, see rhythm.rs)
    let _ = crate::rhythm::update(core, id).await;
    if auto && !ids.is_empty() {
        crate::downloads::auto_download(core, ids.iter().take(3).copied().collect());
    }
    if !ids.is_empty() {
        let queued = auto_queue(core, id, &ids).await?;
        if !queued.is_empty() {
            core.data_changed("queue");
            if core.set().b("queueDl") {
                crate::downloads::auto_download(core, queued);
            }
        }
        let list = ids.clone();
        let found = core
            .db
            .read(move |c| {
                let show = db::row(c, "SELECT id, title, subscribed, notify FROM shows WHERE id=?", [id])?;
                let Some(show) = show.filter(|s| db::i(s, "subscribed") != 0 && db::i(s, "notify") != 0) else { return Ok(None) };
                let sql = format!(
                    "SELECT id, title FROM episodes WHERE id IN ({}) AND pub_date >= ? ORDER BY pub_date DESC",
                    list.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")
                );
                let eps = rows(c, &sql, [now_ms() - 7 * 86_400_000])?;
                Ok((!eps.is_empty()).then(|| json!({ "show": { "id": show["id"], "title": show["title"] }, "eps": eps })))
            })
            .await?;
        if let Some(n) = found {
            queue_new_episodes(core, n);
        }
    }
    Ok(ids)
}

/// Puts the new episodes `ids` of the show `id` into 'Up next' if the show asks for it (shows.auto_queue: 1 = at the end, 2 = at the
/// top). Only for subscribed shows, and not: the first load of a feed (all its episodes are new - the back catalogue when subscribing,
/// also on a device that got the subscription by synchronisation), episodes published more than 7 days ago (an archive that is
/// republished), played episodes, trailers and episodes that are in 'Up next' already. Several new episodes go in the order of publication (the oldest first). With the
/// setting queueMax only as many as still fit; episodes in 'Up next' are never pushed out. 'Up next' then no longer counts as started
/// from a playlist. Returns the ids put into 'Up next'.
pub async fn auto_queue(core: &Arc<Core>, id: i64, ids: &[i64]) -> anyhow::Result<Vec<i64>> {
    let max = core.set().i("queueMax");
    let list = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    let ids_n = ids.len();
    core.db
        .write(move |c| {
            let mode = db::one::<i64, _>(c, "SELECT auto_queue FROM shows WHERE id=? AND subscribed=1", [id])?.unwrap_or(0);
            let total = db::one::<i64, _>(c, "SELECT COUNT(*) FROM episodes WHERE show_id=?", [id])?.unwrap_or(0);
            if mode == 0 || total <= ids_n as i64 {
                return Ok(vec![]);
            }
            let sql = format!(
                "SELECT id FROM episodes WHERE id IN ({list}) AND pub_date >= ? AND played = 0 AND ep_type <> 'trailer'
                   AND id NOT IN (SELECT episode_id FROM queue) ORDER BY pub_date, id"
            );
            let mut new = db::col::<i64, _>(c, &sql, [now_ms() - 7 * 86_400_000])?;
            let cur = db::col::<i64, _>(c, "SELECT episode_id FROM queue ORDER BY ord", [])?;
            if max > 0 {
                new.truncate((max - cur.len() as i64).max(0) as usize);
            }
            if new.is_empty() {
                return Ok(vec![]);
            }
            let all: Vec<i64> = if mode == 2 { new.iter().chain(cur.iter()).copied().collect() } else { cur.iter().chain(new.iter()).copied().collect() };
            db::tx(c, |c| {
                db::exec(c, "DELETE FROM queue", [])?;
                for (k, e) in all.iter().enumerate() {
                    db::exec(c, "INSERT INTO queue(ord, episode_id) VALUES(?, ?)", rusqlite::params![k as i64 + 1, e])?;
                }
                db::set_meta(c, "queue_playlist", 0)
            })?;
            Ok(new)
        })
        .await
}

/// Ids of the broadcasts of a show that are live now (see live_items in db.rs)
async fn live_ids(core: &Arc<Core>, id: i64) -> Vec<i64> {
    core.db.read(move |c| db::col::<i64, _>(c, "SELECT id FROM live_items WHERE show_id=? AND status='live'", [id])).await.unwrap_or_default()
}

/// After an update: if a subscribed show with notifications on has gone live (a broadcast is 'live' now that was not before, and its end
/// has not passed), the UI is told ('notify:live' { show: { id, title }, item: { id, title } } - it shows the notification in its language,
/// if notifications of new episodes are on). Only one notification per update, for the newest broadcast.
async fn notify_live(core: &Arc<Core>, id: i64, before: &[i64]) {
    let before = before.to_vec();
    let now = now_ms();
    let found = core
        .db
        .read(move |c| {
            let Some(show) = db::row(c, "SELECT id, title FROM shows WHERE id=? AND subscribed=1 AND notify=1", [id])? else { return Ok(None) };
            let items = rows(c, "SELECT id, title FROM live_items WHERE show_id=? AND status='live' AND (end_at=0 OR end_at>=?) ORDER BY start_at DESC", rusqlite::params![id, now])?;
            Ok(items
                .into_iter()
                .find(|r| !before.contains(&db::i(r, "id")))
                .map(|item| json!({ "show": { "id": show["id"], "title": show["title"] }, "item": item })))
        })
        .await
        .ok()
        .flatten();
    if let Some(n) = found
        && core.set().b("notifyNew")
    {
        core.emit("notify:live", n);
        core.data_changed("feeds");
    }
}

/// New episodes for the notification: collected and passed on to the UI as one message ('notify:new' - the UI shows the notification in
/// its language) at the end of a full update, or 3 seconds after the last one otherwise
fn queue_new_episodes(core: &Arc<Core>, n: Value) {
    let generation = {
        let mut m = lock(&core.misc);
        m.new_eps.push(n);
        m.new_eps_gen += 1;
        m.new_eps_gen
    };
    let wait = if core.updater.running.load(Ordering::SeqCst) { 600 } else { 3 };
    let me = core.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        if lock(&me.misc).new_eps_gen == generation {
            flush_new_episodes(&me);
        }
    });
}

fn flush_new_episodes(core: &Arc<Core>) {
    let eps = {
        let mut m = lock(&core.misc);
        m.new_eps_gen += 1;
        std::mem::take(&mut m.new_eps)
    };
    if !eps.is_empty() && core.set().b("notifyNew") {
        core.emit("notify:new", json!(eps));
    }
}

/// Updates all subscribed shows (the ones not updated for the longest time first) and reports progress to the UI ('refresh:state').
/// The time is remembered so that the interval of the automatic update counts correctly. Individual broken feeds do not abort anything.
/// Permanently unreachable shows (see feeds::is_dead) are skipped at startup and otherwise tried at most once a day (a margin of one hour
/// keeps a daily update interval from skipping them every second day). Since 3.5.5 the automatic rounds (not force: not 'Refresh all')
/// also update resting podcasts at most once a day (see resting) - Podping and the daily update still catch their return.
pub async fn refresh_all(core: &Arc<Core>, force: bool, startup: bool) {
    let up = &core.updater;
    if up.running.swap(true, Ordering::SeqCst) {
        // already running: wait for its end
        let notified = up.done.notified();
        if up.running.load(Ordering::SeqCst) {
            notified.await;
        }
        return;
    }
    let last = core.set().i("lastRefresh");
    core.set_settings(&json!({ "prevRefresh": last, "lastRefresh": now_ms() }), None);
    let now = now_ms();
    let ids: Vec<i64> = core
        .db
        .read(|c| {
            rows(c, "SELECT id, fail_count, first_fail, last_fail, fail_perm, rhythm, last_refresh FROM shows WHERE subscribed=1 ORDER BY last_refresh IS NOT NULL, last_refresh", [])
        })
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| !feeds::is_dead(r, now) || (!startup && now - db::i(r, "last_fail") >= 23 * 3_600_000))
        .filter(|r| force || !resting(db::s(r, "rhythm"), now) || now - db::i(r, "last_refresh") >= 23 * 3_600_000)
        .map(|r| db::i(&r, "id"))
        .collect();
    let total = ids.len();
    core.emit("refresh:state", json!({ "running": true, "done": 0, "total": total }));
    let sem = Arc::new(Semaphore::new(6));
    let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut tasks = Vec::new();
    for id in ids {
        let (core, sem, done) = (core.clone(), sem.clone(), done.clone());
        tasks.push(tauri::async_runtime::spawn(async move {
            let _permit = sem.acquire().await;
            // (individual feeds are allowed to fail - the failure is recorded in the database)
            let _ = refresh(&core, id, force).await;
            let n = done.fetch_add(1, Ordering::SeqCst) + 1;
            core.emit("refresh:state", json!({ "running": true, "done": n, "total": total }));
        }));
    }
    for t in tasks {
        let _ = t.await;
    }
    // New episodes may make values of other devices applicable (synchronisation) and pending gpodder actions possible
    let me = core.clone();
    tauri::async_runtime::spawn(async move { me.sync.after_refresh(&me).await });
    up.running.store(false, Ordering::SeqCst);
    up.done.notify_waiters();
    flush_new_episodes(core);
    core.emit("refresh:state", json!({ "running": false, "done": total, "total": total }));
    core.data_changed("feeds");
}

/// A resting podcast (since 3.5.5, see rhythm.rs): in a pause after its seasons or its rhythm, or without a rhythm and without a new
/// episode for half a year; since 3.5.6 also one that its feed declares finished or whose declared plan has ended
fn resting(rhythm: &str, now: i64) -> bool {
    let Ok(r) = serde_json::from_str::<crate::rhythm::Rhythm>(rhythm) else { return false };
    matches!(r.state.as_str(), "pause" | "complete" | "ended") || (matches!(r.kind.as_str(), "irregular" | "unknown") && r.last > 0 && now - r.last > 180 * 86_400_000)
}

/// Updates around the expected release (since 3.5.5, see rhythm.rs; checked every 10 minutes, only while automatic updates are on): a
/// podcast whose next episode is expected now is updated every hour from half an hour before the usual hour until six hours after it
/// (without a usual hour: every two hours from 6 a.m. until the evening of that day); while it is due, until the grace time ends.
pub async fn expected_tick(core: &Arc<Core>) {
    static LAST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    let now = now_ms();
    if now - LAST.load(Ordering::SeqCst) < 10 * 60_000 || running(core) {
        return;
    }
    LAST.store(now, Ordering::SeqCst);
    if crate::settings::interval_ms(&core.set().s("interval")).unwrap_or(0) <= 0 {
        return;
    }
    let shows = core.db.read(|c| rows(c, "SELECT id, rhythm, last_refresh FROM shows WHERE subscribed=1 AND rhythm <> ''", [])).await.unwrap_or_default();
    for sh in shows {
        let Ok(r) = serde_json::from_str::<crate::rhythm::Rhythm>(db::s(&sh, "rhythm")) else { continue };
        if !due_now(&r, now) || now - db::i(&sh, "last_refresh") < if r.hour.is_some() { 3_600_000 } else { 2 * 3_600_000 } {
            continue;
        }
        let _ = refresh(core, db::i(&sh, "id"), false).await;
    }
}

/// Is the time of an expected release now (see expected_tick)?
fn due_now(r: &crate::rhythm::Rhythm, now: i64) -> bool {
    if r.next <= 0 || !matches!(r.state.as_str(), "active" | "due" | "new_season") {
        return false;
    }
    let h = 3_600_000;
    let (from, to) = if r.hour.is_some() { (r.next - h / 2, r.next + 6 * h) } else { (r.next - 6 * h, r.next + 8 * h) };
    let grace = ((r.period * 0.5).max(1.0) * 86_400_000.0) as i64;
    (from..=to).contains(&now) || (r.state == "due" && now <= r.next + grace)
}

/// Is a full update running?
pub fn running(core: &Core) -> bool {
    core.updater.running.load(Ordering::SeqCst)
}

/// Called every minute: updates all podcasts when the configured interval has elapsed. If the update at startup is disabled, an overdue
/// update is made up for at the earliest 15 minutes after program start.
pub async fn auto_refresh_tick(core: &Arc<Core>) {
    let (iv, on_start, last) = {
        let s = core.set();
        (crate::settings::interval_ms(&s.s("interval")).unwrap_or(0), s.b("onStart"), s.i("lastRefresh"))
    };
    if !on_start && now_ms() - core.started < 15 * 60_000 {
        return;
    }
    if iv > 0 && now_ms() - last >= iv {
        refresh_all(core, false, false).await;
    }
    expected_tick(core).await;
}
