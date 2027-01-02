//! The interface between the UI and the program: a single Tauri command `call(ch, args)`. The UI calls it through window.podcasts (see
//! ui/bridge.js) with the name of a channel ('shows:list', 'eps:progress', ...) and its arguments; [`dispatch`] runs the matching function
//! and returns its result as JSON. An error is returned to the UI as a rejected promise with the message.
//!
//! Every function corresponds to an entry of window.podcasts in bridge.js.

use crate::core::{Core, lock, now_ms};
use crate::db::{cats_of, col, exec, i, one, row, rows, s, tx};
use crate::util::{arg, arg_b, arg_f, arg_i, arg_s, ids_of};
use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::sync::Arc;
use tauri::Manager;

/// The command called by the UI
#[tauri::command]
pub async fn call(core: tauri::State<'_, Arc<Core>>, ch: String, args: Vec<Value>) -> Result<Value, String> {
    let core = core.inner().clone();
    let t0 = std::time::Instant::now();
    let r = dispatch(&core, &ch, &args).await.map_err(|e| e.to_string());
    let ms = t0.elapsed().as_millis();
    if ms > 150 {
        log::perf("ipc", &ch, ms);
    }
    r
}

/// Logging of slow calls (only in debug builds)
mod log {
    pub fn perf(kind: &str, what: &str, ms: u128) {
        if cfg!(debug_assertions) {
            eprintln!("[perf] {kind} {what}: {ms} ms");
        }
    }
}

/// Runs a read-only database function on a reading connection
async fn rd<T: Send + 'static>(core: &Arc<Core>, f: impl FnOnce(&Connection) -> Result<T> + Send + 'static) -> Result<T> {
    core.db.read(f).await
}
/// Runs a database function on the writing connection
async fn wr<T: Send + 'static>(core: &Arc<Core>, f: impl FnOnce(&Connection) -> Result<T> + Send + 'static) -> Result<T> {
    core.db.write(f).await
}

/// A playlist name: trimmed, at most 200 characters, 'Playlist' if empty
fn clean_name(name: &str) -> String {
    let n: String = name.trim().chars().take(200).collect();
    if n.is_empty() { "Playlist".into() } else { n }
}

/// Creates a playlist with the episodes `ids` (in this order); returns its id
pub(crate) fn create_playlist(c: &Connection, name: &str, ids: &[i64]) -> Result<i64> {
    let now = now_ms();
    let uid = hex::encode(rand::random::<[u8; 16]>());
    tx(c, |c| {
        exec(c, "INSERT INTO playlists(name, created_at, updated_at, uid) VALUES(?, ?, ?, ?)", params![clean_name(name), now, now, uid])?;
        let id = c.last_insert_rowid();
        for (k, e) in ids.iter().enumerate() {
            exec(c, "INSERT OR IGNORE INTO playlist_items(playlist_id, episode_id, ord) VALUES(?, ?, ?)", params![id, e, k as i64 + 1])?;
        }
        Ok(id)
    })
}

/// Covers of the podcasts in a playlist (for its picture), in the order of their first episode in the list: at most 16; with more than 16
/// podcasts the first 15 and more = true (the UI shows '…' as the 16th)
fn playlist_covers(c: &Connection, id: i64) -> Result<(Vec<String>, bool)> {
    let imgs: Vec<String> = rows(
        c,
        "SELECT COALESCE(s.image_url, MIN(e.image_url)) AS img, MIN(i.ord) AS o FROM playlist_items i JOIN episodes e ON e.id = i.episode_id
         JOIN shows s ON s.id = e.show_id WHERE i.playlist_id = ? GROUP BY s.id ORDER BY o",
        [id],
    )?
    .iter()
    .map(|r| s(r, "img").to_string())
    .collect();
    Ok(if imgs.len() > 16 { (imgs[..15].to_vec(), true) } else { (imgs, false) })
}

/// A playlist row with its covers. A smart playlist (column rules) gets its number, length and covers from its rules (they are worked
/// out every time, see smartlist.rs) and its rules as 'rules' (an ordinary playlist: rules = null).
fn with_covers(c: &Connection, mut p: Value) -> Result<Value> {
    let rules = p.get("rules").and_then(Value::as_str).and_then(|t| serde_json::from_str::<Value>(t).ok()).and_then(|v| crate::smartlist::clean(&v));
    let (covers, more) = match &rules {
        Some(r) => {
            let (n, secs, covers, more) = crate::smartlist::summary(c, r)?;
            p["n"] = json!(n);
            p["secs"] = json!(secs);
            (covers, more)
        }
        None => playlist_covers(c, i(&p, "id"))?,
    };
    p["rules"] = rules.unwrap_or(Value::Null);
    p["covers"] = json!(covers);
    p["more"] = json!(more);
    Ok(p)
}

/// The episodes of a playlist in their order (ordinary: its entries; smart: what its rules find now)
pub(crate) fn playlist_ids(c: &Connection, id: i64) -> Result<Vec<i64>> {
    match crate::smartlist::rules_of(c, id)? {
        Some(r) => crate::smartlist::ids(c, &r),
        None => col::<i64, _>(c, "SELECT episode_id FROM playlist_items WHERE playlist_id=? ORDER BY ord", [id]),
    }
}

/// Moves the entry with the episode `ep` in the queue (pid None) or in the playlist `pid`: to = 'up' | 'down' | 'top' | 'bottom' or the new
/// index (drag and drop). The order is rewritten as 1, 2, 3, ... Returns true if something moved.
fn move_in(c: &Connection, ep: i64, to: &Value, pid: Option<i64>) -> Result<bool> {
    let mut ids: Vec<i64> = match pid {
        None => col(c, "SELECT episode_id FROM queue ORDER BY ord", [])?,
        Some(p) => col(c, "SELECT episode_id FROM playlist_items WHERE playlist_id=? ORDER BY ord", [p])?,
    };
    let Some(k) = ids.iter().position(|x| *x == ep) else { return Ok(false) };
    let k = k as i64;
    let j = match to {
        Value::Number(n) => n.as_i64().unwrap_or(k).clamp(0, ids.len() as i64 - 1),
        Value::String(x) => match x.as_str() {
            "up" => k - 1,
            "down" => k + 1,
            "top" => 0,
            "bottom" => ids.len() as i64 - 1,
            _ => k,
        },
        _ => k,
    };
    if j < 0 || j >= ids.len() as i64 || j == k {
        return Ok(false);
    }
    let e = ids.remove(k as usize);
    ids.insert(j as usize, e);
    tx(c, |c| {
        match pid {
            None => {
                exec(c, "DELETE FROM queue", [])?;
                for (n, e) in ids.iter().enumerate() {
                    exec(c, "INSERT INTO queue(ord, episode_id) VALUES(?, ?)", params![n as i64 + 1, e])?;
                }
            }
            Some(p) => {
                for (n, e) in ids.iter().enumerate() {
                    exec(c, "UPDATE playlist_items SET ord=? WHERE playlist_id=? AND episode_id=?", params![n as i64 + 1, p, e])?;
                }
            }
        }
        Ok(())
    })?;
    Ok(true)
}

/// A user change of the queue turns it into an own list (it is no longer the playlist it was started from, see queue_playlist)
fn queue_own(c: &Connection) -> Result<()> {
    exec(c, "UPDATE sync_meta SET v=0 WHERE k='queue_playlist'", [])?;
    Ok(())
}

/// The 'Latest episodes' view only shows the episodes of the period chosen in the settings: adds sc.since (earliest publication date in
/// ms, 0 = no limit), computed here so that 'since the last update' always uses the current update time. 'History': only what was heard
/// after the history was last cleared (sc.after).
fn with_since(core: &Arc<Core>, sc: &Value) -> Value {
    let mut sc = sc.clone();
    let st = core.set();
    match sc["kind"].as_str() {
        Some("history") => sc["after"] = json!(st.i("histClear")),
        Some("latest") => {
            let ms = crate::settings::latest_range_ms(&st.s("latestRange")).unwrap_or(0);
            sc["since"] = json!(if ms == -1 { st.i("prevRefresh") } else if ms > 0 { now_ms() - ms } else { 0 });
        }
        _ => {}
    }
    sc
}

/// Listening statistics of a period: total time, average per day, episodes/podcasts heard, top 5 podcasts and top 5 categories. An episode
/// counts as heard after 5 minutes of listening; episodes shorter than 15 minutes after one third of their length. The listening time of a
/// category is the sum of the listening times of its podcasts (several categories: each counts fully).
fn stats_get(c: &Connection, period: &str) -> Result<Value> {
    let n: i64 = match period {
        "14d" => 14,
        "1m" => 30,
        "6m" => 182,
        "1y" => 365,
        "all" => 0,
        _ => 7,
    };
    let from = if n > 0 { crate::util::day_before(n - 1) } else { "0000-00-00".into() };
    let total = row(c, "SELECT COALESCE(SUM(seconds),0) AS s, MIN(day) AS first FROM listen_log WHERE day >= ?", [&from])?.unwrap_or_default();
    let secs = total["s"].as_f64().unwrap_or(0.0);
    let days = if n > 0 {
        n
    } else {
        let first = chrono::NaiveDate::parse_from_str(s(&total, "first"), "%Y-%m-%d").unwrap_or_else(|_| chrono::Local::now().date_naive());
        ((chrono::Local::now().date_naive() - first).num_days() + 1).max(1)
    };
    let q = row(
        c,
        "SELECT COUNT(*) AS eps, COUNT(DISTINCT show_id) AS pods FROM (SELECT l.episode_id, l.show_id FROM listen_log l LEFT JOIN episodes e ON e.id = l.episode_id
         WHERE l.day >= ? GROUP BY l.episode_id HAVING SUM(l.seconds) >= CASE WHEN e.duration > 0 AND e.duration < 900 THEN e.duration / 3.0 ELSE 300 END)",
        [&from],
    )?
    .unwrap_or_default();
    let by_show = rows(
        c,
        "SELECT l.show_id AS id, MAX(l.show_title) AS st, SUM(l.seconds) AS secs, s.title, s.cats
         FROM listen_log l LEFT JOIN shows s ON s.id = l.show_id WHERE l.day >= ? GROUP BY l.show_id ORDER BY secs DESC",
        [&from],
    )?;
    Ok(json!({
        "seconds": secs, "days": days, "avg": secs / days as f64, "episodes": i(&q, "eps"), "podcasts": i(&q, "pods"),
        "topShows": by_show.iter().take(5).map(|r| json!({ "id": r["id"], "title": show_title(r), "seconds": r["secs"] })).collect::<Vec<_>>(),
        "topCats": top_cats(&by_show, 5),
    }))
}

/// Title of a show in the statistics (the current one, otherwise the one noted with the listening)
fn show_title(r: &Value) -> String {
    let t = s(r, "title");
    if !t.is_empty() { t.into() } else if !s(r, "st").is_empty() { s(r, "st").into() } else { "?".into() }
}

/// The categories with the most listening time
fn top_cats(by_show: &[Value], n: usize) -> Vec<Value> {
    let mut cat: Vec<(String, f64)> = vec![];
    for r in by_show {
        if s(r, "title").is_empty() {
            continue;
        }
        for c in cats_of(s(r, "cats")) {
            let secs = r["secs"].as_f64().unwrap_or(0.0);
            match cat.iter_mut().find(|x| x.0 == c) {
                Some(x) => x.1 += secs,
                None => cat.push((c, secs)),
            }
        }
    }
    cat.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    cat.into_iter().take(n).map(|(name, seconds)| json!({ "name": name, "seconds": seconds })).collect()
}

/// Review of the year (from 15 December to 15 January, only with statistics on): the listening of one calendar year. null without
/// listening in that year.
fn stats_review(c: &Connection, year: i64) -> Result<Value> {
    let (from, to) = (format!("{year}-01-01"), format!("{year}-12-31"));
    let total = row(c, "SELECT COALESCE(SUM(seconds),0) AS s, COUNT(DISTINCT day) AS days FROM listen_log WHERE day BETWEEN ? AND ?", [&from, &to])?.unwrap_or_default();
    if total["s"].as_f64().unwrap_or(0.0) <= 0.0 {
        return Ok(Value::Null);
    }
    let heard = row(
        c,
        "SELECT COUNT(*) AS eps, COUNT(DISTINCT show_id) AS pods FROM (SELECT l.episode_id, l.show_id FROM listen_log l LEFT JOIN episodes e ON e.id = l.episode_id
         WHERE l.day BETWEEN ? AND ? GROUP BY l.episode_id HAVING SUM(l.seconds) >= CASE WHEN e.duration > 0 AND e.duration < 900 THEN e.duration / 3.0 ELSE 300 END)",
        [&from, &to],
    )?
    .unwrap_or_default();
    let by_show = rows(
        c,
        "SELECT l.show_id AS id, MAX(l.show_title) AS st, SUM(l.seconds) AS secs, COUNT(DISTINCT l.episode_id) AS eps, s.title, s.cats, s.image_url
         FROM listen_log l LEFT JOIN shows s ON s.id = l.show_id WHERE l.day BETWEEN ? AND ? GROUP BY l.show_id ORDER BY secs DESC",
        [&from, &to],
    )?;
    let days = rows(c, "SELECT day, SUM(seconds) AS secs FROM listen_log WHERE day BETWEEN ? AND ? GROUP BY day ORDER BY day", [&from, &to])?;
    let (mut months, mut weekdays) = (vec![0.0f64; 12], vec![0.0f64; 7]); // (weekdays: 0 = Monday)
    let (mut streak, mut cur, mut prev): (i64, i64, Option<chrono::NaiveDate>) = (0, 0, None);
    let mut top: Option<&Value> = days.first();
    for d in &days {
        let Ok(dt) = chrono::NaiveDate::parse_from_str(s(d, "day"), "%Y-%m-%d") else { continue };
        use chrono::Datelike;
        let secs = d["secs"].as_f64().unwrap_or(0.0);
        months[dt.month0() as usize] += secs;
        weekdays[dt.weekday().num_days_from_monday() as usize] += secs;
        cur = if prev.is_some_and(|p| (dt - p).num_days() == 1) { cur + 1 } else { 1 };
        prev = Some(dt);
        streak = streak.max(cur);
        if top.is_none_or(|t| secs > t["secs"].as_f64().unwrap_or(0.0)) {
            top = Some(d);
        }
    }
    let first = row(
        c,
        "SELECT l.episode_id AS id, e.title, COALESCE(s.title, l.show_title) AS show, COALESCE(e.image_url, s.image_url) AS image
         FROM listen_log l LEFT JOIN episodes e ON e.id = l.episode_id LEFT JOIN shows s ON s.id = l.show_id WHERE l.day BETWEEN ? AND ? ORDER BY l.day, l.rowid LIMIT 1",
        [&from, &to],
    )?;
    let top_ep = row(
        c,
        "SELECT l.episode_id AS id, e.title, COALESCE(s.title, MAX(l.show_title)) AS show, COALESCE(e.image_url, s.image_url) AS image, SUM(l.seconds) AS secs
         FROM listen_log l LEFT JOIN episodes e ON e.id = l.episode_id LEFT JOIN shows s ON s.id = l.show_id WHERE l.day BETWEEN ? AND ? AND e.id IS NOT NULL
         GROUP BY l.episode_id ORDER BY secs DESC LIMIT 1",
        [&from, &to],
    )?;
    let (y0, y1) = (crate::util::year_start(year as i32), crate::util::year_start(year as i32 + 1));
    let new_subs = one::<i64, _>(c, "SELECT COUNT(*) FROM shows WHERE subscribed = 1 AND added_at >= ? AND added_at < ?", [y0, y1])?.unwrap_or(0);
    let prev_year =
        one::<f64, _>(c, "SELECT COALESCE(SUM(seconds),0) FROM listen_log WHERE day BETWEEN ? AND ?", [format!("{}-01-01", year - 1), format!("{}-12-31", year - 1)])?.unwrap_or(0.0);
    let titled = |v: Option<Value>| v.filter(|x| !s(x, "title").is_empty()).unwrap_or(Value::Null);
    Ok(json!({
        "year": year, "seconds": total["s"], "days": total["days"], "episodes": i(&heard, "eps"), "podcasts": i(&heard, "pods"), "streak": streak,
        "newSubs": new_subs, "prevYear": prev_year,
        "topDay": top.map(|t| json!({ "day": t["day"], "seconds": t["secs"] })), "months": months, "weekdays": weekdays,
        "topShows": by_show.iter().take(5).map(|r| json!({ "id": r["id"], "title": show_title(r), "image": s(r, "image_url"), "seconds": r["secs"], "eps": r["eps"] })).collect::<Vec<_>>(),
        "topCats": top_cats(&by_show, 3), "first": titled(first), "topEp": titled(top_ep),
    }))
}

/// Saves information about a show edited by the user (name, publisher, description, copyright, language, categories, auto-download,
/// notify, number of downloads to keep). Deviations from the feed are marked in user_edits so that later feed updates do not overwrite them.
/// Clearing a field gives the value back to the feed.
fn shows_update(c: &Connection, id: i64, p: &Value) -> Result<(bool, bool)> {
    let Some(sh) = row(c, "SELECT * FROM shows WHERE id=?", [id])? else { return Ok((false, false)) };
    if !p.is_object() {
        return Ok((false, false));
    }
    let mut ed = crate::feeds::parse_edits(sh["user_edits"].as_str());
    let mut set: Vec<(&str, rusqlite::types::Value)> = vec![];
    use rusqlite::types::Value as V;
    for f in ["title", "author", "description", "copyright", "language"] {
        let Some(v) = p[f].as_str() else { continue };
        let mut v: String = v.trim().chars().take(if f == "description" { 8000 } else { 500 }).collect();
        if f == "language" {
            v = v.to_lowercase().split(['-', '_']).next().unwrap_or("").chars().take(8).collect();
        }
        if f == "title" && v.is_empty() {
            continue;
        }
        if v.is_empty() {
            ed.remove(f);
        } else if v != s(&sh, f) {
            ed.insert(f.into(), json!(true));
        }
        set.push((f, V::Text(v)));
    }
    if let Some(a) = p["cats"].as_array() {
        let mut cats: Vec<String> = vec![];
        for c in a {
            let t: String = c.as_str().map(String::from).unwrap_or_else(|| c.to_string()).trim().chars().take(100).collect();
            if !t.is_empty() && !cats.contains(&t) {
                cats.push(t);
            }
        }
        cats.truncate(20);
        if cats.is_empty() {
            ed.remove("cats");
        } else if cats != cats_of(s(&sh, "cats")) {
            ed.insert("cats".into(), json!(true));
        }
        set.push(("cats", V::Text(json!(cats).to_string())));
    }
    if let Some(b) = p["auto_download"].as_bool() {
        set.push(("auto_download", V::Integer(b as i64)));
    }
    if let Some(b) = p["notify"].as_bool() {
        set.push(("notify", V::Integer(b as i64)));
    }
    // (own groups of the podcast, see groups.rs)
    if p.get("groups").is_some_and(Value::is_array) {
        set.push(("groups", V::Text(json!(crate::groups::clean(&crate::groups::names_of(&p["groups"]))).to_string())));
    }
    // (put new episodes into 'Up next': 0 = no, 1 = at the end, 2 = at the top)
    if let Some(m) = p["auto_queue"].as_i64().filter(|m| (0..=2).contains(m)) {
        set.push(("auto_queue", V::Integer(m)));
    }
    let mut rules = false;
    match &p["dl_keep_n"] {
        Value::Null if p.get("dl_keep_n").is_some() => {
            set.push(("dl_keep_n", V::Null));
            rules = true;
        }
        Value::Number(n) if n.as_i64().is_some_and(|x| crate::settings::DL_KEEP.contains(&x)) => {
            set.push(("dl_keep_n", V::Integer(n.as_i64().unwrap())));
            rules = true;
        }
        _ => {}
    }
    set.push(("user_edits", V::Text(serde_json::Value::Object(ed).to_string())));
    let sql = format!("UPDATE shows SET {} WHERE id=?", set.iter().map(|(k, _)| format!("{k}=?")).collect::<Vec<_>>().join(", "));
    let mut ps: Vec<V> = set.into_iter().map(|(_, v)| v).collect();
    ps.push(V::Integer(id));
    exec(c, &sql, rusqlite::params_from_iter(ps))?;
    Ok((true, rules))
}

/// Runs the function of a channel
pub async fn dispatch(core: &Arc<Core>, ch: &str, a: &[Value]) -> Result<Value> {
    let id = arg_i(a, 0);
    Ok(match ch {
        /* ---------- Shows ---------- */
        // Subscribed shows for the overview - including the number of new unplayed episodes (since 14 days before subscribing) and the
        // date of the newest episode. fail_count > 0 = the last update failed (warning sign on the tile), dead = permanently unreachable
        "shows:list" => {
            let list = rd(core, |c| {
                rows(
                    c,
                    "SELECT s.id, s.feed_url, s.title, s.author, s.image_url, s.is_video, s.auto_download, s.auto_queue, s.groups, s.language, s.cats, s.last_refresh,
                       s.fail_count, s.first_fail, s.last_fail, s.fail_perm,
                       (SELECT COUNT(*) FROM episodes e WHERE e.show_id=s.id AND e.played=0 AND e.pub_date > s.added_at - 1209600000) AS unplayed,
                       (SELECT MAX(pub_date) FROM episodes e WHERE e.show_id=s.id) AS latest
                     FROM shows s WHERE s.subscribed=1 ORDER BY latest DESC",
                    [],
                )
            })
            .await?;
            let now = now_ms();
            json!(list.into_iter().map(|mut x| {
                x["dead"] = json!(crate::feeds::is_dead(&x, now));
                x["groups"] = json!(crate::groups::parse(s(&x, "groups")));
                x
            }).collect::<Vec<_>>())
        }
        // Search in the subscribed shows ('Shows' view, see db::search_shows)
        "shows:search" => {
            let (q, f) = (arg_s(a, 0), arg(a, 1).clone());
            json!(rd(core, move |c| crate::db::search_shows(c, &q, &f)).await?)
        }
        // One show with its episode count (detail page)
        // (auth_user = user name of the login of a private feed, see auth.rs; the password is never given to the UI)
        // Podcasts and episodes of the subscriptions at a place (since 3.5.1, the name of <podcast:location> compared without case; the
        // same OpenStreetMap object counts too): { shows: [{ id, title, image_url }], eps: [{ id, title, show_title, image_url }] }, at most
        // 50 each
        "shows:byPlace" => {
            let (name, osm) = (arg_s(a, 0).trim().to_lowercase(), arg_s(a, 1).trim().to_ascii_uppercase());
            rd(core, move |c| {
                let cond = "place<>'' AND (lower(json_extract(place, '$.name'))=?1 OR (?2<>'' AND json_extract(place, '$.osm')=?2))";
                let shows = rows(c, &format!("SELECT id, title, image_url FROM shows WHERE subscribed=1 AND {cond} ORDER BY title COLLATE NOCASE LIMIT 50"), params![name, osm])?;
                let eps = rows(
                    c,
                    &format!(
                        "SELECT e.id, e.title, s.title AS show_title, COALESCE(e.image_url, s.image_url) AS image_url FROM episodes e JOIN shows s ON s.id=e.show_id
                         WHERE s.subscribed=1 AND {} ORDER BY e.pub_date DESC LIMIT 50",
                        cond.replace("place", "e.place")
                    ),
                    params![name, osm],
                )?;
                Ok(json!({ "shows": shows, "eps": eps }))
            })
            .await?
        }
        // Import from other podcast apps (see appimport.rs, since 3.5.2): read = file dialog and summary, run (subscribe?) = import,
        // cancel = forget the file read
        "appimport:read" => crate::appimport::read(core).await?,
        // An own clip of an episode saved as a file (see clips.rs, since 3.5.2): id, start, end in seconds
        // Local audio files and audio books (see local.rs, since 3.5.3): choose a folder -> { added: [show ids], none } or null
        "local:addFolder" => crate::local::add_folder(core).await?,
        // The next file of a local podcast (an audio book) after episode `id`, or null
        "local:next" => json!(
            rd(core, move |c| one::<i64, _>(
                c,
                "SELECT n.id FROM episodes e JOIN shows s ON s.id = e.show_id JOIN episodes n ON n.show_id = e.show_id AND n.episode_no > e.episode_no
                 WHERE e.id=? AND s.feed_url LIKE 'local:%' ORDER BY n.episode_no LIMIT 1",
                [id]
            ))
            .await?
        ),
        // Opens the folder of a local podcast in the file manager
        "local:open" => {
            let url = rd(core, move |c| one::<String, _>(c, "SELECT feed_url FROM shows WHERE id=?", [id])).await?.unwrap_or_default();
            if let Some(dir) = crate::local::folder_of(&url).filter(|d| d.is_dir()) {
                crate::platform::open_path(core, &dir.to_string_lossy());
            }
            Value::Null
        }
        "clips:export" => crate::clips::export(core, id, arg_f(a, 1), arg_f(a, 2)).await?,
        // Notes and bookmarks as Markdown (since 3.5.4, see notesexport.rs): arg 0 = id, 1 = 'ep' | 'show' | 'all', 2 = heading of the file;
        // notes:export saves the file ({ name, n } / { n: 0 } / null), notes:markdown returns { name, text, n }
        "notes:export" => crate::notesexport::export(core, crate::notesexport::Scope::of(&arg_s(a, 1), id), &arg_s(a, 2)).await?,
        // Picture of a quote from a transcript (since 3.5.4): arg 0 = PNG as Base64, 1 = file name -> { name } / null
        "quote:saveImage" => crate::notesexport::save_quote_image(core, &arg_s(a, 0), &arg_s(a, 1)).await?,
        // State of the Podping connection for the settings (since 3.5.4, see podping.rs)
        "podping:status" => crate::podping::status(core),
        "notes:markdown" => {
            let (name, text, n) = crate::notesexport::build(core, crate::notesexport::Scope::of(&arg_s(a, 1), id), &arg_s(a, 2)).await?;
            json!({ "name": name, "text": text, "n": n })
        }
        "appimport:readApple" => crate::appimport::read_apple_library(core).await?,
        "appimport:hasApple" => json!(crate::appimport::apple_library().is_some()),
        "appimport:run" => crate::appimport::run(core, arg_b(a, 0)).await?,
        "appimport:cancel" => {
            crate::appimport::cancel();
            Value::Null
        }
        "shows:get" => rd(core, move |c| {
            row(c, "SELECT s.*, (SELECT COUNT(*) FROM episodes WHERE show_id=s.id) AS ep_count, (SELECT user FROM feed_auth WHERE show_id=s.id) AS auth_user
                    FROM shows s WHERE id=?", [id])
        })
        .await?
        .unwrap_or(Value::Null),
        // Seasons and trailer of a show (show page): seasons = [{ season, name, n }] (only if the feed numbers its episodes by seasons),
        // trailer = the newest episode marked as trailer (<itunes:episodeType>trailer</itunes:episodeType>) or null
        // Podroll of a show (podcasts it recommends, see podroll.rs) as cards; [] with the setting 'podroll' off
        "podroll:show" => json!(crate::podroll::of_show(core, arg_i(a, 0)).await?),
        // Section 'Recommended by your podcasts' of the start page (from the podrolls of the subscriptions); [] or one section
        "podroll:home" => json!(crate::podroll::home(core).await?),
        "shows:seasons" => {
            rd(core, move |c| {
                let seasons = rows(
                    c,
                    "SELECT season, MAX(season_name) AS name, COUNT(*) AS n FROM episodes WHERE show_id=? AND season IS NOT NULL AND season >= 0
                     GROUP BY season ORDER BY season",
                    [id],
                )?;
                let trailer = row(
                    c,
                    &format!("SELECT {} FROM episodes e JOIN shows s ON s.id=e.show_id WHERE e.show_id=? AND e.ep_type='trailer' ORDER BY e.pub_date DESC LIMIT 1", crate::db::LIGHT),
                    [id],
                )?;
                Ok(json!({ "seasons": seasons, "trailer": trailer }))
            })
            .await?
        }
        // Preview of a show by feed address (without subscribing); if it is already subscribed, the existing one is opened
        // (optional: user name and password of a private feed, entered after the answer 'AUTH_REQUIRED', see auth.rs)
        "shows:preview" => {
            let url = arg_s(a, 0);
            if !arg_s(a, 1).trim().is_empty() {
                crate::auth::set_pending(&url, &arg_s(a, 1), &arg_s(a, 2));
            }
            let u2 = url.clone();
            match rd(core, move |c| crate::feeds::find_subscribed_by_url(c, &u2)).await? {
                Some((sid, _)) => json!(sid),
                None => crate::feeds::load_feed(core, &url, false).await?["showId"].clone(),
            }
        }
        // Subscribes by feed address; reports duplicate=true if the podcast is already subscribed (then nothing is added)
        "shows:subscribe" => {
            if !arg_s(a, 1).trim().is_empty() {
                crate::auth::set_pending(&arg_s(a, 0), &arg_s(a, 1), &arg_s(a, 2));
            }
            let r = crate::feeds::load_feed(core, &arg_s(a, 0), true).await?;
            if r["duplicate"] != true {
                core.data_changed("shows");
            }
            json!({ "showId": r["showId"], "duplicate": r["duplicate"] == true, "title": r["title"] })
        }
        // Subscribes an already loaded preview show ('Subscribe' button); also checks for duplicates
        "shows:subscribeId" => {
            let r = wr(core, move |c| {
                let Some(sh) = row(c, "SELECT id, title, author, subscribed FROM shows WHERE id=?", [id])? else { return Ok(json!({ "duplicate": false })) };
                if i(&sh, "subscribed") == 1 {
                    return Ok(json!({ "duplicate": true, "showId": id, "title": sh["title"] }));
                }
                if let Some((d, t)) = crate::feeds::find_subscribed_by_name(c, s(&sh, "title"), s(&sh, "author"), id)? {
                    return Ok(json!({ "duplicate": true, "showId": d, "title": t }));
                }
                exec(c, "UPDATE shows SET subscribed=1, added_at=? WHERE id=?", params![now_ms(), id])?;
                Ok(json!({ "duplicate": false, "showId": id }))
            })
            .await?;
            if r["duplicate"] == false && r["showId"].is_number() {
                core.data_changed("shows");
            }
            r
        }
        // Unsubscribes from a show (episodes with a playback position are kept); auto-download is switched off
        "shows:unsubscribe" => {
            wr(core, move |c| exec(c, "UPDATE shows SET subscribed=0, auto_download=0 WHERE id=?", [id])).await?;
            core.data_changed("shows");
            Value::Null
        }
        "shows:setAuto" => {
            let on = arg_b(a, 1) as i64;
            wr(core, move |c| exec(c, "UPDATE shows SET auto_download=? WHERE id=?", [on, id])).await?;
            Value::Null
        }
        // Put new episodes of a show into 'Up next' by themselves: 0 = no, 1 = at the end, 2 = at the top (see updater::auto_queue)
        "shows:setAutoQueue" => {
            let m = arg_i(a, 1).clamp(0, 2);
            wr(core, move |c| exec(c, "UPDATE shows SET auto_queue=? WHERE id=?", [m, id])).await?;
            core.data_changed("shows");
            Value::Null
        }
        // Updates a single show (id) or all of them (id = null) without a conditional request (a single show is always tried, also if it is
        // permanently unreachable - that is the 'Try again' of the info window)
        "shows:refresh" => {
            if id != 0 {
                let r = crate::updater::refresh(core, id, true).await;
                core.data_changed("feeds");
                r?;
            } else {
                crate::updater::refresh_all(core, true, false).await;
            }
            Value::Null
        }
        // Id of the newest episode of a show (for the context menu 'Play/Download latest episode')
        "shows:latestEp" => json!(rd(core, move |c| one::<i64, _>(c, "SELECT id FROM episodes WHERE show_id=? ORDER BY pub_date DESC, id DESC LIMIT 1", [id])).await?),
        // All details for the podcast info window
        // Release rhythm of a podcast (since 3.5.5, see rhythm.rs): { kind, days, dom, hour, state, next, last, breaks, period, at }
        "shows:rhythm" => json!(crate::rhythm::get(core, id).await?),
        // Reminders 'Listen later' (since 3.5.5, see reminders.rs): arg 1 = time (ms)
        "remind:set" => crate::reminders::set(core, id, arg_i(a, 1)).await?,
        "remind:clear" => crate::reminders::clear(core, id).await?,
        "remind:list" => crate::reminders::list(core).await?,
        // Episodes with a person in all podcasts (since 3.5.5, Podcast Index, see directory::by_person): arg 0 = the name
        "people:elsewhere" => json!(crate::directory::by_person(core, &arg_s(a, 0)).await?),
        // Quick actions of the app icon and Siri suggestions (since 3.5.5, see shortcuts.rs)
        "app:shortcuts" => {
            crate::shortcuts::set(core, arg(a, 0).clone());
            Value::Null
        }
        "app:shortcutTake" => json!(crate::shortcuts::take()),
        "app:donate" => {
            crate::shortcuts::donate(&arg_s(a, 0));
            Value::Null
        }
        // Notification of a due reminder with a 'Play' button (Android; elsewhere false - the UI then uses app:notify)
        // Picture in picture on Android (since 3.5.5): { w, h } = aspect ratio of the video
        "media:pip" => {
            crate::mobile::pip(core, arg(a, 0).clone());
            Value::Null
        }
        "remind:notify" => json!(crate::mobile::remind(core, arg(a, 0).clone())),
        "shows:info" => {
            rd(core, move |c| {
                let Some(sh) = row(c, "SELECT * FROM shows WHERE id=?", [id])? else { return Ok(Value::Null) };
                let cnt = row(c, "SELECT COUNT(*) AS n, SUM(played=0) AS u, MAX(pub_date) AS latest FROM episodes WHERE show_id=?", [id])?.unwrap_or_default();
                Ok(json!({
                    "id": sh["id"], "title": sh["title"], "author": s(&sh, "author"), "description": s(&sh, "description"), "copyright": s(&sh, "copyright"),
                    "feed_url": sh["feed_url"], "image_url": sh["image_url"], "language": s(&sh, "language"), "cats": cats_of(s(&sh, "cats")),
                    "auto_download": sh["auto_download"], "auto_queue": sh["auto_queue"], "groups": crate::groups::parse(s(&sh, "groups")), "added_at": sh["added_at"], "last_refresh": sh["last_refresh"],
                    "edited": !crate::feeds::parse_edits(sh["user_edits"].as_str()).is_empty(), "ep_count": i(&cnt, "n"), "unplayed": i(&cnt, "u"),
                    "latest": i(&cnt, "latest"), "subscribed": sh["subscribed"], "notify": sh["notify"], "dl_keep_n": sh["dl_keep_n"],
                    "fail_count": sh["fail_count"], "first_fail": sh["first_fail"], "last_error": s(&sh, "last_error"),
                    "dead": crate::feeds::is_dead(&sh, now_ms()), "auth_user": crate::auth::user_of(c, id)?,
                }))
            })
            .await?
        }
        // Discard manual changes: reload the feed and take over its values (if that fails, nothing is changed)
        "shows:resetInfo" => {
            let r = crate::feeds::reset_info(core, id).await?;
            core.data_changed("shows");
            json!(r)
        }
        "shows:update" => {
            let p = arg(a, 1).clone();
            let (ok, rules) = wr(core, move |c| shows_update(c, id, &p)).await?;
            if rules {
                crate::downloads::schedule_rules(core);
            }
            if ok {
                core.data_changed("shows");
            }
            json!(ok)
        }
        // Mark all episodes of a show as played (with the setting 'delete after playing' their downloads are deleted too, except the kept ones)
        "shows:markAllPlayed" => {
            let done = wr(core, move |c| {
                exec(c, "UPDATE episodes SET played=1, position=0 WHERE show_id=?", [id])?;
                col::<i64, _>(c, "SELECT id FROM episodes WHERE show_id=? AND dl_state='done'", [id])
            })
            .await?;
            for e in done {
                crate::downloads::auto_delete_after_play(core, e).await;
            }
            core.data_changed("eps");
            Value::Null
        }

        /* ---------- Statistics and history ---------- */
        // Adds listened seconds to the episode of today (only with statistics on; single reports are capped at 15 minutes)
        "stats:add" => {
            let secs = arg_f(a, 1);
            if core.set().b("stats") && secs.is_finite() && secs > 0.0 {
                let day = crate::util::day_str(now_ms());
                wr(core, move |c| {
                    if let Some(e) = row(c, "SELECT e.id, e.show_id, s.title FROM episodes e JOIN shows s ON s.id=e.show_id WHERE e.id=?", [id])? {
                        exec(
                            c,
                            "INSERT INTO listen_log(day, episode_id, show_id, show_title, seconds) VALUES(?,?,?,?,?)
                             ON CONFLICT(day, episode_id) DO UPDATE SET seconds = seconds + excluded.seconds",
                            params![day, i(&e, "id"), i(&e, "show_id"), s(&e, "title"), secs.min(900.0)],
                        )?;
                    }
                    Ok(())
                })
                .await?;
            }
            Value::Null
        }
        // Resets the listening statistics (settings, tab 'Other'): deletes the whole listening log - the statistics and the review of the
        // year start again from zero. Positions, played marks and the history are not touched.
        "stats:reset" => {
            wr(core, |c| exec(c, "DELETE FROM listen_log", [])).await?;
            Value::Null
        }
        "stats:get" => {
            let p = arg_s(a, 0);
            rd(core, move |c| stats_get(c, &p)).await?
        }
        "stats:review" => {
            let year = arg_i(a, 0);
            if !core.set().b("stats") || !(2000..=9999).contains(&year) { Value::Null } else { rd(core, move |c| stats_review(c, year)).await? }
        }
        // 'History': removing one episode (it comes back when it is heard again: hist_hide keeps the time of the playback it hides) and
        // clearing the whole history (everything heard before now)
        "history:remove" => {
            wr(core, move |c| exec(c, "UPDATE episodes SET hist_hide = COALESCE(last_played, 0) WHERE id=?", [id])).await?;
            core.data_changed("eps");
            Value::Null
        }
        // 'Don't show again' for an episode in 'Continue listening' (Recommendations): hidden up to its last playback - listening to it
        // again (and again not finishing it) brings it back (see home.rs)
        "home:hideCont" => {
            wr(core, move |c| exec(c, "UPDATE episodes SET cont_hide = MAX(COALESCE(last_played, 0), 1) WHERE id=?", [id])).await?;
            core.data_changed("eps");
            Value::Null
        }
        "history:clear" => {
            core.set_settings(&json!({ "histClear": now_ms() }), None);
            core.data_changed("eps");
            core.public_settings()
        }

        /* ---------- Directories and recommendations ---------- */
        // Podcast search in the directories. opts = { country ('all' = all countries), fields }
        "search:query" => {
            let t: String = arg_s(a, 0).trim().chars().take(200).collect();
            if t.is_empty() {
                json!([])
            } else {
                let o = arg(a, 1);
                let c = if o["country"] == "all" { "all".into() } else { crate::directory::valid_country(core, o["country"].as_str().unwrap_or("")) };
                let list = crate::directory::search(core, &t, &c, &o["fields"]).await?;
                json!(crate::directory::visible_results(core, list).await?)
            }
        }
        // Charts. opts = { country ('all' = all countries), genre (0 = all categories), lang (only with all countries, '' = all) }
        "search:top" => {
            let o = arg(a, 0);
            let c = if o["country"] == "all" { "all".into() } else { crate::directory::valid_country(core, o["country"].as_str().unwrap_or("")) };
            let lang = o["lang"].as_str().filter(|l| l.len() == 2 && l.bytes().all(|b| b.is_ascii_lowercase())).unwrap_or("");
            let g = o["genre"].as_i64().or_else(|| o["genre"].as_str().and_then(|x| x.parse().ok())).unwrap_or(0);
            let genre = if crate::directory::GENRES.iter().any(|(x, _)| *x == g) { g } else { 0 };
            let list = crate::directory::charts(core, &c, genre, lang).await?;
            json!(crate::directory::visible_results(core, list).await?)
        }
        // Podcasts the user does not want to be suggested any more: block one, count them, reset the list
        "discover:block" => {
            let (u, t) = (crate::feeds::norm_url(&arg_s(a, 0)), arg_s(a, 1).chars().take(300).collect::<String>());
            wr(core, move |c| exec(c, "INSERT OR REPLACE INTO discover_blocked(feed_url_norm, title, blocked_at) VALUES(?,?,?)", params![u, t, now_ms()])).await?;
            Value::Null
        }
        "discover:blockedCount" => json!(rd(core, |c| one::<i64, _>(c, "SELECT COUNT(*) FROM discover_blocked", [])).await?.unwrap_or(0)),
        "discover:unblockAll" => {
            wr(core, |c| exec(c, "DELETE FROM discover_blocked", [])).await?;
            Value::Null
        }
        // Sections of the 'Recommendations' view (see home.rs); opts = { q, fields }
        "home:sections" => {
            let o = arg(a, 0).clone();
            json!(rd(core, move |c| crate::home::build(c, &o)).await?)
        }
        // Recommendations from outside the subscriptions; loaded separately so that the own sections appear at once
        "home:external" => {
            let on = {
                let st = core.set();
                st.b("recExternal") && st.b("homeOn")
            };
            if on { json!(crate::directory::external_recommendations(core).await?) } else { json!([]) }
        }

        /* ---------- Episodes ---------- */
        // Episode lists: count and (paginated) sections for the UI's virtual list; 'sc' describes the view (see db::scope)
        "eps:count" => {
            let sc = with_since(core, arg(a, 0));
            json!(rd(core, move |c| crate::db::count(c, &sc)).await?)
        }
        "eps:range" => {
            let (sc, off, lim) = (with_since(core, arg(a, 0)), arg_i(a, 1), arg_i(a, 2));
            json!(rd(core, move |c| crate::db::range(c, &sc, off, lim)).await?)
        }
        // Chapters, transcripts and people of an episode: what exists, without loading anything (the people of the episode, otherwise the
        // ones of its show)
        "eps:extras" => {
            let core_toc = core.set().b("autoToc");
            rd(core, move |c| {
                let Some(e) = row(c, "SELECT id, show_id, audio_url, mime, is_video, chapters_url, chapters_inline, transcripts, soundbites, social, dl_path, my_chapters FROM episodes WHERE id=?", [id])? else {
                    return Ok(Value::Null);
                };
                let tr: Vec<Value> = serde_json::from_str(s(&e, "transcripts")).unwrap_or_default();
                let local = crate::db::one::<i64, _>(c, "SELECT 1 FROM local_tr WHERE episode_id=?", [id])?.is_some();
                let mut people = rows(c, "SELECT DISTINCT name, name_key, role, img, href FROM people WHERE episode_id=? ORDER BY id", [id])?;
                if people.is_empty() {
                    people = rows(c, "SELECT DISTINCT name, name_key, role, img, href FROM people WHERE show_id=? AND episode_id IS NULL ORDER BY id", [i(&e, "show_id")])?;
                }
                let own = !s(&e, "my_chapters").is_empty();
                Ok(json!({
                    "chapters": own || !s(&e, "chapters_inline").is_empty() || !s(&e, "chapters_url").is_empty(),
                    // (since 3.5.5: the episode has own chapters of the user, see mychapters.rs; feedChapters = chapters of the podcast in the
                    // feed - then no own chapters are offered)
                    "ownChapters": own, "feedChapters": !s(&e, "chapters_inline").is_empty() || !s(&e, "chapters_url").is_empty(),
                    // (chapters may come from the file, or - since 3.5.3 - be made from the transcript, see toc.rs)
                    "maybeChapters": (i(&e, "is_video") == 0 && crate::extras::is_mp3(s(&e, "mime"), s(&e, "audio_url")))
                        || crate::local::is_mp4_file(s(&e, "dl_path"))
                        || ((!tr.is_empty() || local) && core_toc),
                    "transcript": !tr.is_empty() || local, "localTr": local, "people": people,
                    // (since 3.5.0: the soundbites of the feed, [{ start, dur, title }])
                    "soundbites": serde_json::from_str::<Value>(s(&e, "soundbites")).unwrap_or_else(|_| json!([])),
                    // (since 3.5.1: the protocol of the place to discuss the episode, '' = none; the comments come with eps:comments)
                    "social": serde_json::from_str::<Vec<crate::feedparse::Social>>(s(&e, "social")).ok()
                        .and_then(|l| l.iter().find(|x| x.protocol == "activitypub").or(l.first()).map(|x| x.protocol.clone())).unwrap_or_default(),
                }))
            })
            .await?
        }
        "eps:chapters" => json!(crate::extras::chapters(core, id).await),
        // Own chapters (since 3.5.5, see mychapters.rs): arg 1 = the list [[start, title]] ([] removes them) -> the list as eps:chapters gives it
        "chapters:set" => crate::mychapters::set(core, id, arg(a, 1)).await?,
        // The chapters of an episode as a chapter file of Podcasting 2.0 (Save dialog) -> { name, n } / { n: 0 } / null
        "chapters:export" => crate::mychapters::export(core, id).await?,
        // Comments on an episode (see comments.rs, since 3.5.1); arg 1 = true reads them anew
        "eps:comments" => {
            if arg_b(a, 1) {
                crate::comments::forget(Some(id));
            }
            crate::comments::of_episode(core, id).await?
        }
        "eps:transcript" => crate::extras::transcript(core, id).await,
        // Transcripts made on this device (see whisper.rs): state, models, jobs
        "tr:status" => crate::whisper::status(core),
        "tr:getModel" => json!(crate::whisper::get_model(core, &arg_s(a, 0))),
        "tr:cancelModel" => {
            crate::whisper::cancel_model();
            Value::Null
        }
        "tr:deleteModel" => {
            crate::whisper::delete_model(core, &arg_s(a, 0));
            crate::whisper::status(core)
        }
        "tr:start" => json!(crate::whisper::start(core, id)),
        "tr:cancel" => {
            crate::whisper::cancel(core, id);
            Value::Null
        }
        "tr:delete" => {
            crate::whisper::delete(core, id).await?;
            core.data_changed("transcripts");
            Value::Null
        }
        // State of the transcript search index (see trindex.rs): { indexed, pending }
        "trindex:status" => rd(core, crate::trindex::status).await?,

        /* ---------- Chromecast (see cast.rs) ---------- */
        // Starts a search of 8 seconds (results also arrive as the event 'cast:devices') and returns what is known so far
        "cast:discover" => crate::cast::discover(core),
        // Connects to a device (id from the list) and starts the receiver app on it; the state arrives as the event 'cast:status'
        "cast:connect" => crate::cast::connect(core, &arg_s(a, 0)).await?,
        // load / play / pause / seek / rate / stop with an argument (see cast::command)
        "cast:cmd" => {
            crate::cast::command(core, &arg_s(a, 0), arg(a, 1))?;
            Value::Null
        }
        // The device of the running session or null
        "cast:active" => crate::cast::active(core),

        /* ---------- Android (see mobile.rs; does nothing on the desktop) ---------- */
        // Player state for the notification, the lock screen, the widget and Android Auto
        // Shake detection of the sleep timer (Android, see mobile.rs)
        "media:shake" => {
            crate::mobile::shake(core, arg_b(a, 0));
            Value::Null
        }
        "media:state" => {
            crate::mobile::state(core, arg(a, 0).clone());
            Value::Null
        }
        // One episode with details of its show
        // The versions of the media file of an episode (see alternates.rs) and the choice of one ('' = automatic)
        "eps:alternates" => rd(core, move |c| crate::alternates::list(c, id)).await?,
        "eps:setAlt" => {
            let url = arg_s(a, 1);
            wr(core, move |c| {
                let main: String = crate::db::one(c, "SELECT audio_url FROM episodes WHERE id=?", [id])?.unwrap_or_default();
                let alts = crate::alternates::parse(&crate::db::one::<String, _>(c, "SELECT alternates FROM episodes WHERE id=?", [id])?.unwrap_or_default());
                let ok = url.is_empty() || url == main || alts.iter().any(|x| x.url == url);
                if ok {
                    exec(c, "UPDATE episodes SET alt_choice=? WHERE id=?", params![url, id])?;
                    // (also for an episode without versions, so that a media_url left over is cleared)
                    exec(c, "UPDATE episodes SET media_url='' WHERE id=? AND alternates='[]'", [id])?;
                    crate::alternates::apply(c, crate::alternates::pref(), "e.id = ?", &[&id])?;
                }
                crate::alternates::list(c, id)
            })
            .await?
        }
        "eps:get" => rd(core, move |c| {
            // (art_big, since 3.5.6: the cover in a large size for Chromecast, the lock screen and CarPlay - the episode's, else the show's)
            row(
                c,
                "SELECT e.*, s.title AS show_title, s.image_url AS show_image, s.author AS show_author,
                   COALESCE(NULLIF(e.image_big, ''), e.image_url, NULLIF(s.image_big, ''), s.image_url, '') AS art_big
                 FROM episodes e JOIN shows s ON s.id=e.show_id WHERE e.id=?",
                [id],
            )
        })
        .await?
        .unwrap_or(Value::Null),
        // Saves the playback position; 'played' marks the episode as finished (position back to 0). Also remembers the duration if the feed
        // did not provide one.
        "eps:progress" => {
            let (pos, dur, played) = (arg_f(a, 1), arg_f(a, 2).round() as i64, arg_b(a, 3));
            wr(core, move |c| {
                if played {
                    exec(c, "UPDATE episodes SET played=1, position=0, last_played=? WHERE id=?", params![now_ms(), id])
                } else {
                    exec(
                        c,
                        "UPDATE episodes SET position=?, duration=CASE WHEN duration=0 AND ?>0 THEN ? ELSE duration END, played=0, last_played=? WHERE id=?",
                        params![pos, dur, dur, now_ms(), id],
                    )
                }
            })
            .await?;
            Value::Null
        }
        // Manually mark an episode as played/unplayed (marking as played also deletes its download with 'delete after playing')
        "eps:setPlayed" => {
            let on = arg_b(a, 1);
            wr(core, move |c| exec(c, "UPDATE episodes SET played=?, position=0 WHERE id=?", params![on as i64, id])).await?;
            if on {
                crate::downloads::auto_delete_after_play(core, id).await;
            }
            core.data_changed("eps");
            Value::Null
        }
        // Mark a download to be kept permanently (never deleted automatically) or remove the mark
        "eps:setKeep" => {
            let on = arg_b(a, 1) as i64;
            wr(core, move |c| exec(c, "UPDATE episodes SET dl_keep=? WHERE id=?", params![on, id])).await?;
            core.data_changed("eps");
            Value::Null
        }
        // Own note of an episode ('' removes it; synchronised, searchable - see db::search_cond)
        "eps:setNote" => {
            let note = crate::db::clean_note(&arg_s(a, 1));
            wr(core, move |c| exec(c, "UPDATE episodes SET note=? WHERE id=?", params![note, id])).await?;
            core.data_changed("eps");
            Value::Null
        }
        // Groups of the podcasts (see groups.rs):
        //   groups:list              -> [{ name, n }] the groups of the subscribed podcasts with their number of podcasts
        //   groups:set (id, [names]) -> the groups of a podcast (stored, cleaned list)
        //   groups:rename (old, new) / groups:delete (name) -> changes all podcasts in that group; returns their number
        "groups:list" => rd(core, crate::groups::list).await?,
        "groups:set" => {
            let names = crate::groups::names_of(arg(a, 1));
            let g = wr(core, move |c| crate::groups::set(c, id, &names)).await?;
            core.data_changed("shows");
            json!(g)
        }
        "groups:rename" | "groups:delete" => {
            let (old, new) = (arg_s(a, 0), if ch == "groups:rename" { Some(arg_s(a, 1)) } else { None });
            let n = wr(core, move |c| crate::groups::change(c, &old, new.as_deref())).await?;
            core.data_changed("shows");
            json!(n)
        }
        // The podcasts that have rated episodes (filter of the view 'Favorites'), by name
        "eps:ratedShows" => json!(
            rd(core, |c| rows(c, "SELECT id, title FROM shows WHERE id IN (SELECT show_id FROM episodes WHERE rating > 0) ORDER BY title COLLATE NOCASE", []))
                .await?
        ),
        // Own rating of an episode: 1-5 stars, 0 = remove the rating ('Favorites'; synchronised across devices)
        "eps:setRating" => {
            let r = arg_i(a, 1).clamp(0, 5);
            wr(core, move |c| exec(c, "UPDATE episodes SET rating=? WHERE id=?", params![r, id])).await?;
            core.data_changed("eps");
            Value::Null
        }
        "eps:setSaved" => {
            let on = arg_b(a, 1);
            wr(core, move |c| exec(c, "UPDATE episodes SET saved=?, saved_at=? WHERE id=?", params![on as i64, on.then(now_ms), id])).await?;
            core.data_changed("eps");
            Value::Null
        }
        // People: the ones of a show (whole show), and one person with the shows and the number of episodes in which they appear
        // Live broadcasts (<podcast:liveItem>, see live_items in db.rs). The status of the feed is taken as it is, except that a broadcast
        // marked 'live' whose end has passed counts as ended (feeds are often updated late).
        //   live:show (show id) -> the broadcasts of a show for its page: running ones first, then the announced ones by start, then the
        //                          ended ones of the last 30 days (newest first, at most 3)
        //   live:now             -> the running broadcasts of the subscribed shows (start page), with title and cover of the show
        "live:show" => {
            let now = now_ms();
            json!(rd(core, move |c| rows(
                c,
                "SELECT * FROM (SELECT l.*, CASE WHEN l.status='live' AND l.end_at>0 AND l.end_at<?1 THEN 'ended' ELSE l.status END AS state
                   FROM live_items l WHERE l.show_id=?2)
                 WHERE state<>'ended' OR start_at=0 OR start_at>?1-30*86400000
                 ORDER BY CASE state WHEN 'live' THEN 0 WHEN 'pending' THEN 1 ELSE 2 END,
                   CASE WHEN state='pending' THEN start_at ELSE -start_at END
                 LIMIT 20",
                params![now, id],
            ).map(|v| {
                // (at most 3 ended ones)
                let mut ended = 0;
                v.into_iter().filter(|r| r["state"] != "ended" || { ended += 1; ended <= 3 }).collect::<Vec<_>>()
            }))
            .await?)
        }
        "live:now" => {
            let now = now_ms();
            json!(rd(core, move |c| rows(
                c,
                "SELECT l.*, 'live' AS state, s.title AS show_title, s.image_url AS show_image FROM live_items l JOIN shows s ON s.id=l.show_id
                 WHERE s.subscribed=1 AND l.status='live' AND (l.end_at=0 OR l.end_at>=?) ORDER BY l.start_at DESC",
                [now],
            ))
            .await?)
        }
        "people:show" => {
            json!(rd(core, move |c| rows(c, "SELECT name, name_key, role, img, href FROM people WHERE show_id=? AND episode_id IS NULL GROUP BY name_key, role ORDER BY id", [id])).await?)
        }
        "people:get" => {
            let k = arg_s(a, 0).trim().to_lowercase();
            rd(core, move |c| {
                let list = rows(c, "SELECT name, role, img, href, show_id, episode_id FROM people WHERE name_key=?", [&k])?;
                if list.is_empty() {
                    return Ok(Value::Null);
                }
                let pick = |f: &str| list.iter().find(|r| !s(r, f).is_empty()).map(|r| r[f].clone()).unwrap_or(Value::Null);
                let mut show_ids: Vec<i64> = vec![];
                for r in &list {
                    if !show_ids.contains(&i(r, "show_id")) {
                        show_ids.push(i(r, "show_id"));
                    }
                }
                let ph = vec!["?"; show_ids.len()].join(",");
                let shows: Vec<Value> = rows(
                    c,
                    &format!("SELECT id, title, author, image_url, subscribed FROM shows WHERE id IN ({ph}) ORDER BY subscribed DESC, title COLLATE NOCASE"),
                    rusqlite::params_from_iter(show_ids.iter()),
                )?
                .into_iter()
                .map(|mut sh| {
                    sh["host"] = json!(list.iter().any(|r| i(r, "show_id") == i(&sh, "id") && r["episode_id"].is_null()));
                    sh
                })
                .collect();
                let mut roles: Vec<String> = vec![];
                for r in &list {
                    let role = s(r, "role").to_string();
                    if !roles.contains(&role) {
                        roles.push(role);
                    }
                }
                let eps: std::collections::HashSet<i64> = list.iter().filter(|r| !r["episode_id"].is_null()).map(|r| i(r, "episode_id")).collect();
                Ok(json!({ "name": list[0]["name"], "key": k, "img": pick("img"), "href": pick("href"), "roles": roles, "shows": shows, "episodes": eps.len() }))
            })
            .await?
        }

        /* ---------- Update notice ---------- */
        "update:state" => lock(&core.misc).update_info.clone().unwrap_or(Value::Null),
        "update:check" => crate::update::check(core).await,
        // 'Restart and update' (see update.rs): only returns if the installation failed
        "update:install" => {
            crate::update::install_now(core).await?;
            Value::Null
        }

        /* ---------- Queue ('Up next') ---------- */
        // What is left to hear in 'Up next' (since 3.5.2, for 'ends at'): { secs = the remaining time of its episodes (length minus
        // position; the episode playing - arg 0 - is left out, the UI knows its rest), unknown = episodes without a known length }
        "queue:remaining" => {
            let playing = arg_i(a, 0);
            rd(core, move |c| {
                let (secs, unknown): (f64, i64) = c.query_row(
                    "SELECT COALESCE(SUM(CASE WHEN e.duration > 0 THEN MAX(e.duration - e.position, 0) ELSE 0 END), 0),
                            COALESCE(SUM(e.duration <= 0), 0)
                     FROM queue q JOIN episodes e ON e.id = q.episode_id WHERE e.id <> ?",
                    [playing],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                Ok(json!({ "secs": secs, "unknown": unknown }))
            })
            .await?
        }
        // Listening time planner (since 3.5.2): unplayed episodes of the subscriptions that fill a time span. Args: minutes, speed, group
        // ('' = all subscriptions), order ('new' = newest first, 'old' = oldest first, 'short' = shortest first). Episodes already begun
        // come first; trailers, episodes in 'Up next', the episode playing (arg 4) and episodes without a known length are left out. An
        // episode is taken if its rest (at that speed) still fits; the result: { eps: [{ id, title, show_title, image_url, rest }], secs }.
        "queue:plan" => {
            let (mins, speed, group, order, playing) = (arg_f(a, 0), arg_f(a, 1).clamp(0.5, 4.0), arg_s(a, 2).to_string(), arg_s(a, 3).to_string(), arg_i(a, 4));
            rd(core, move |c| crate::planner::plan(c, mins, speed, &group, &order, playing)).await?
        }
        "queue:ids" => json!(rd(core, |c| col::<i64, _>(c, "SELECT episode_id FROM queue ORDER BY ord", [])).await?),
        // Adds an episode (front or back); the order is stored in 'ord' (front = smallest value minus 1)
        "queue:add" => {
            let next = arg_b(a, 1);
            wr(core, move |c| {
                let sql = if next { "SELECT COALESCE(MIN(ord),1)-1 FROM queue" } else { "SELECT COALESCE(MAX(ord),0)+1 FROM queue" };
                let o = one::<i64, _>(c, sql, [])?.unwrap_or(1);
                exec(c, "INSERT OR REPLACE INTO queue(ord, episode_id) VALUES(?,?)", params![o, id])?;
                queue_own(c)
            })
            .await?;
            core.data_changed("queue");
            Value::Null
        }
        // Removes an episode; removing the episode that starts playing (auto) does not turn the queue into an own list
        "queue:remove" => {
            let auto = arg_b(a, 1);
            wr(core, move |c| {
                exec(c, "DELETE FROM queue WHERE episode_id=?", [id])?;
                if !auto {
                    queue_own(c)?;
                }
                Ok(())
            })
            .await?;
            core.data_changed("queue");
            Value::Null
        }
        "queue:clear" => {
            wr(core, |c| {
                exec(c, "DELETE FROM queue", [])?;
                queue_own(c)
            })
            .await?;
            core.data_changed("queue");
            Value::Null
        }
        // Moves an episode of the queue: to = 'up' | 'down' | 'top' | 'bottom' or the new index
        "queue:move" => {
            let to = arg(a, 1).clone();
            if wr(core, move |c| {
                let m = move_in(c, id, &to, None)?;
                if m {
                    queue_own(c)?;
                }
                Ok(m)
            })
            .await?
            {
                core.data_changed("queue");
            }
            Value::Null
        }
        // The playlist the queue was started from (playlists:play), as long as it was not changed - null if the queue is an own list
        "queue:source" => rd(core, |c| {
            let pid = crate::db::meta(c, "queue_playlist")?;
            if pid == 0 || one::<i64, _>(c, "SELECT 1 FROM queue LIMIT 1", [])?.is_none() {
                return Ok(Value::Null);
            }
            Ok(row(c, "SELECT id, name FROM playlists WHERE id=?", [pid])?.unwrap_or(Value::Null))
        })
        .await?,
        // Saves the queue as a new playlist (in its order); the queue then counts as started from it
        "queue:saveAs" => {
            let name = arg_s(a, 0);
            let pid = wr(core, move |c| {
                let ids = col::<i64, _>(c, "SELECT episode_id FROM queue ORDER BY ord", [])?;
                let pid = create_playlist(c, &name, &ids)?;
                crate::db::set_meta(c, "queue_playlist", pid)?;
                Ok(pid)
            })
            .await?;
            core.data_changed("playlists");
            core.data_changed("queue");
            json!(pid)
        }
        // Takes the next episode of the queue
        "queue:pop" => {
            let r = wr(core, |c| {
                let Some(r) = row(c, "SELECT ord, episode_id FROM queue ORDER BY ord LIMIT 1", [])? else { return Ok(None) };
                exec(c, "DELETE FROM queue WHERE ord=?", [i(&r, "ord")])?;
                Ok(Some(i(&r, "episode_id")))
            })
            .await?;
            if r.is_some() {
                core.data_changed("queue");
            }
            json!(r)
        }

        /* ---------- Playlists ---------- */
        /* ---------- Private feeds (see auth.rs) ---------- */
        // Ids of the shows with a login (their episodes are streamed through the media server)
        "auth:shows" => json!(rd(core, |c| crate::db::col::<i64, _>(c, "SELECT show_id FROM feed_auth", [])).await?),
        // Sets (user name, password) or removes (empty user name) the login of a show; then the feed is loaded again with it. Answer:
        // { ok } or { error: 'AUTH_FAILED' / other error of the update }
        "auth:set" => {
            let (user, pass) = (arg_s(a, 1), arg_s(a, 2));
            wr(core, move |c| crate::auth::save(c, id, &user, &pass)).await?;
            core.data_changed("shows");
            match crate::feeds::refresh_show(core, id, true).await {
                Ok(_) => {
                    core.data_changed("episodes");
                    json!({ "ok": true })
                }
                Err(e) => json!({ "error": e.to_string() }),
            }
        }

        /* ---------- Bookmarks (see bookmarks.rs) ---------- */
        // New bookmark (episode, seconds, note) -> the bookmark
        "bookmarks:add" => {
            let (at, note) = (arg_f(a, 1), arg_s(a, 2));
            let b = wr(core, move |c| crate::bookmarks::add(c, id, at, &note)).await?;
            core.data_changed("bookmarks");
            b
        }
        "bookmarks:list" => {
            let q = arg_s(a, 0);
            json!(rd(core, move |c| crate::bookmarks::list(c, &q)).await?)
        }
        "bookmarks:ofEp" => json!(rd(core, move |c| crate::bookmarks::of_episode(c, id)).await?),
        "bookmarks:count" => json!(rd(core, crate::bookmarks::count).await?),
        "bookmarks:note" => {
            let note = arg_s(a, 1);
            wr(core, move |c| crate::bookmarks::set_note(c, id, &note)).await?;
            core.data_changed("bookmarks");
            Value::Null
        }
        "bookmarks:remove" => {
            wr(core, move |c| crate::bookmarks::remove(c, id)).await?;
            core.data_changed("bookmarks");
            Value::Null
        }

        "playlists:list" => rd(core, |c| {
            let list = rows(
                c,
                "SELECT p.id, p.name, p.updated_at, p.rules, COUNT(i.episode_id) AS n, COALESCE(SUM(e.duration), 0) AS secs
                 FROM playlists p LEFT JOIN playlist_items i ON i.playlist_id = p.id LEFT JOIN episodes e ON e.id = i.episode_id GROUP BY p.id ORDER BY p.name COLLATE NOCASE",
                [],
            )?;
            Ok(json!(list.into_iter().map(|p| with_covers(c, p)).collect::<Result<Vec<_>>>()?))
        })
        .await?,
        "playlists:get" => rd(core, move |c| {
            let p = row(
                c,
                "SELECT p.id, p.name, p.rules, COUNT(i.episode_id) AS n, COALESCE(SUM(e.duration), 0) AS secs FROM playlists p LEFT JOIN playlist_items i ON i.playlist_id = p.id
                 LEFT JOIN episodes e ON e.id = i.episode_id WHERE p.id = ? GROUP BY p.id",
                [id],
            )?;
            match p {
                Some(p) => with_covers(c, p),
                None => Ok(Value::Null),
            }
        })
        .await?,
        "playlists:create" => {
            let (name, ids) = (arg_s(a, 0), ids_of(arg(a, 1)));
            let pid = wr(core, move |c| create_playlist(c, &name, &ids)).await?;
            core.data_changed("playlists");
            json!(pid)
        }
        // Smart playlists (see smartlist.rs): create one with a name and rules (returns its id), change the rules of one (an ordinary
        // playlist stays ordinary), and the number and length of the episodes rules would find now (preview in the editor)
        "playlists:createSmart" => {
            let name = arg_s(a, 0);
            let rules = crate::smartlist::clean(arg(a, 1)).ok_or_else(|| anyhow::anyhow!("invalid rules"))?.to_string();
            let pid = wr(core, move |c| {
                let now = now_ms();
                let uid = hex::encode(rand::random::<[u8; 16]>());
                exec(c, "INSERT INTO playlists(name, created_at, updated_at, uid, rules) VALUES(?, ?, ?, ?, ?)", params![clean_name(&name), now, now, uid, rules])?;
                Ok(c.last_insert_rowid())
            })
            .await?;
            core.data_changed("playlists");
            json!(pid)
        }
        "playlists:setRules" => {
            let rules = crate::smartlist::clean(arg(a, 1)).ok_or_else(|| anyhow::anyhow!("invalid rules"))?.to_string();
            wr(core, move |c| exec(c, "UPDATE playlists SET rules=?, updated_at=? WHERE id=? AND rules IS NOT NULL", params![rules, now_ms(), id])).await?;
            core.data_changed("playlists");
            Value::Null
        }
        "playlists:preview" => {
            let rules = crate::smartlist::clean(arg(a, 0)).ok_or_else(|| anyhow::anyhow!("invalid rules"))?;
            rd(core, move |c| {
                let (n, secs, _, _) = crate::smartlist::summary(c, &rules)?;
                Ok(json!({ "n": n, "secs": secs }))
            })
            .await?
        }
        "playlists:rename" => {
            let name = clean_name(&arg_s(a, 1));
            wr(core, move |c| exec(c, "UPDATE playlists SET name=?, updated_at=? WHERE id=?", params![name, now_ms(), id])).await?;
            core.data_changed("playlists");
            Value::Null
        }
        "playlists:delete" => {
            wr(core, move |c| {
                exec(c, "DELETE FROM playlists WHERE id=?", [id])?;
                exec(c, "UPDATE sync_meta SET v=0 WHERE k='queue_playlist' AND v=?", [id])
            })
            .await?;
            core.data_changed("playlists");
            Value::Null
        }
        // Adds an episode at the end; returns false if it is in the playlist already
        "playlists:add" => {
            let ep = arg_i(a, 1);
            let added = wr(core, move |c| {
                // (a smart playlist takes no episodes by hand; the UI does not offer it)
                if one::<i64, _>(c, "SELECT 1 FROM playlist_items WHERE playlist_id=? AND episode_id=?", [id, ep])?.is_some()
                    || crate::smartlist::rules_of(c, id)?.is_some()
                {
                    return Ok(false);
                }
                exec(
                    c,
                    "INSERT INTO playlist_items(playlist_id, episode_id, ord) VALUES(?, ?, (SELECT COALESCE(MAX(ord), 0) + 1 FROM playlist_items WHERE playlist_id=?))",
                    [id, ep, id],
                )?;
                exec(c, "UPDATE playlists SET updated_at=? WHERE id=?", [now_ms(), id])?;
                Ok(true)
            })
            .await?;
            if added {
                core.data_changed("playlists");
            }
            json!(added)
        }
        "playlists:remove" => {
            let ep = arg_i(a, 1);
            wr(core, move |c| {
                exec(c, "DELETE FROM playlist_items WHERE playlist_id=? AND episode_id=?", [id, ep])?;
                exec(c, "UPDATE playlists SET updated_at=? WHERE id=?", [now_ms(), id])
            })
            .await?;
            core.data_changed("playlists");
            Value::Null
        }
        "playlists:move" => {
            let (ep, to) = (arg_i(a, 1), arg(a, 2).clone());
            if wr(core, move |c| {
                let m = move_in(c, ep, &to, Some(id))?;
                if m {
                    exec(c, "UPDATE playlists SET updated_at=? WHERE id=?", [now_ms(), id])?;
                }
                Ok(m)
            })
            .await?
            {
                core.data_changed("playlists");
            }
            Value::Null
        }
        // Plays a playlist (fromEp = null) or one of its episodes: the episode starts (the UI starts it; its id is returned, null if there is
        // none) and the episodes after it become 'Up next', in their order. Episodes that were in 'Up next' already move behind them (without
        // the ones of the playlist), so they play after the playlist. 'Up next' counts as started from the playlist (named in 'Now playing')
        // only if nothing else was in it.
        // Sharing (see playlistshare.rs, since 3.5.0): save as a podcast list ('podlist') or M3U8 ('m3u'); make a playlist of a podcast
        // list chosen by the user, or of its text (arg 0; for the tests)
        "playlists:export" => crate::playlistshare::export(core, id, &arg_s(a, 1)).await?,
        "playlists:import" => match arg(a, 0).as_str() {
            Some(text) => crate::playlistshare::import_text(core, text).await?,
            None => crate::playlistshare::import(core).await?,
        },
        "playlists:play" => {
            let from = arg(a, 1).clone();
            let r = wr(core, move |c| {
                let ids = playlist_ids(c, id)?;
                let start = if from.is_null() { Some(0) } else { ids.iter().position(|x| Some(*x) == from.as_i64().or_else(|| from.as_f64().map(|f| f as i64))) };
                let Some(start) = start.filter(|_| !ids.is_empty()) else { return Ok(None) };
                let next: Vec<i64> = ids[start + 1..].to_vec();
                let taken: std::collections::HashSet<i64> = ids[start..].iter().copied().collect();
                let rest: Vec<i64> = col::<i64, _>(c, "SELECT episode_id FROM queue ORDER BY ord", [])?.into_iter().filter(|e| !taken.contains(e)).collect();
                tx(c, |c| {
                    exec(c, "DELETE FROM queue", [])?;
                    for (k, e) in next.iter().chain(rest.iter()).enumerate() {
                        exec(c, "INSERT INTO queue(ord, episode_id) VALUES(?, ?)", params![k as i64 + 1, e])?;
                    }
                    crate::db::set_meta(c, "queue_playlist", if !rest.is_empty() || next.is_empty() { 0 } else { id })
                })?;
                Ok(Some(ids[start]))
            })
            .await?;
            core.data_changed("queue");
            json!(r)
        }

        /* ---------- Downloads ---------- */
        "dl:start" => {
            crate::downloads::start(core, id).await;
            Value::Null
        }
        "dl:cancel" => {
            crate::downloads::cancel(core, id);
            Value::Null
        }
        "dl:remove" => {
            crate::downloads::remove(core, id).await;
            Value::Null
        }
        "dl:active" => json!(lock(&core.dl.active).iter().map(|(id, s)| json!({ "id": id, "state": s.state, "received": s.received, "total": s.total })).collect::<Vec<_>>()),
        "dl:openFolder" => {
            crate::platform::open_path(core, &core.dl_dir().to_string_lossy());
            Value::Null
        }
        // Podcasts that have downloaded or running downloads (choices of the filter in the 'Downloads' view)
        "dl:shows" => json!(
            rd(core, |c| rows(
                c,
                "SELECT DISTINCT s.id, s.title, s.language, s.cats FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.dl_state IS NOT NULL ORDER BY s.title COLLATE NOCASE",
                []
            ))
            .await?
        ),
        // How many of the downloads (including running ones) are played / unplayed - the played filter is only offered if both exist
        "dl:playedCounts" => rd(core, |c| {
            row(c, "SELECT COALESCE(SUM(played=1),0) AS played, COALESCE(SUM(played=0),0) AS unplayed FROM episodes WHERE dl_state IS NOT NULL", [])
        })
        .await?
        .unwrap_or(Value::Null),
        // The UI reports that an episode was played to the end: with the setting 'delete after playing' its download is removed
        "dl:afterPlayed" => {
            crate::downloads::auto_delete_after_play(core, id).await;
            Value::Null
        }
        "dl:usage" => rd(core, |c| row(c, "SELECT COUNT(*) AS n, COALESCE(SUM(dl_size),0) AS bytes FROM episodes WHERE dl_state='done'", [])).await?.unwrap_or(Value::Null),
        // State of the download rules for the settings: used storage, whether the limit is reached, waiting automatic downloads and why
        "dl:rules" => {
            let bytes = rd(core, |c| one::<i64, _>(c, "SELECT COALESCE(SUM(dl_size),0) FROM episodes WHERE dl_state='done'", [])).await?.unwrap_or(0);
            let pending = crate::downloads::pending_count(core);
            let block = if pending > 0 { crate::downloads::auto_dl_block(core).await } else { "" };
            json!({ "bytes": bytes, "overLimit": crate::downloads::over_limit(core), "pending": pending, "block": block, "net": crate::netkind::connection_kind().await })
        }

        /* ---------- OPML ---------- */
        // Step 1 of the import: choose a file and read its feed list. null = the dialog was cancelled
        "opml:pick" => match crate::platform::pick_file(core, ("OPML", &["opml", "xml"])).await {
            Some(f) => {
                let r = crate::opml::start(core, f.clone()).await;
                // (a temporary copy of a file chosen on Android)
                if crate::platform::is_temp(core, &f) {
                    let _ = tokio::fs::remove_file(&f).await;
                }
                r
            }
            None => Value::Null,
        },
        "opml:analyze" => crate::opml::analyze(core, true).await,
        "opml:retry" => crate::opml::analyze(core, false).await,
        "opml:cancel" => {
            crate::opml::cancel(core);
            Value::Null
        }
        "opml:run" => crate::opml::run(core, arg(a, 0), arg(a, 1)).await,
        "opml:export" => crate::opml::export(core, arg(a, 0)).await?,
        // Saves a feed that could not be read to a file chosen by the user. Returns 'saved', 'cancelled' or 'none'.
        "feed:saveDebug" => {
            let url = arg_s(a, 0).trim().to_string();
            let text = lock(&core.misc).unreadable.iter().find(|(u, _)| *u == url).map(|(_, t)| t.clone());
            match text {
                None => json!("none"),
                Some(text) => {
                    let dir = core.app.path().download_dir().ok();
                    match crate::platform::save_bytes(core, &arg_s(a, 1), dir, "podcasts-feed.xml", ("XML", &["xml"]), text.into_bytes(), None).await? {
                        Some(_) => json!("saved"),
                        None => json!("cancelled"),
                    }
                }
            }
        }

        /* ---------- Backup and restore (see backup.rs) ---------- */
        // Makes a backup and lets the user save it: { name, folder? } or null (cancelled)
        "backup:save" => crate::backup::save(core, &arg_s(a, 0)).await?,
        // Chooses a backup file and checks it: its description (see backup::prepare), null if cancelled
        "backup:pick" => match crate::platform::pick_file(core, ("Podcasts backup", &[crate::backup::EXT])).await {
            Some(f) => {
                let r = crate::backup::prepare(core, &f).await;
                if crate::platform::is_temp(core, &f) {
                    let _ = tokio::fs::remove_file(&f).await;
                }
                r?
            }
            None => Value::Null,
        },
        // Checks a backup of the backup folder by its name: its description
        "backup:open" => match crate::backup::in_folder(core, &arg_s(a, 0)) {
            Some(f) => crate::backup::prepare(core, &f).await?,
            None => anyhow::bail!("BAD_BACKUP"),
        },
        "backup:restore" => crate::backup::restore(core).await?,
        "backup:cancel" => {
            crate::backup::cancel(core);
            Value::Null
        }
        // The backups in the backup folder and the folder itself
        "backup:list" => json!({ "list": crate::backup::list(core), "folder": crate::backup::folder(core).to_string_lossy() }),
        "backup:now" => json!({ "name": crate::backup::write_to_folder(core, false).await? }),
        "backup:openFolder" => {
            let d = crate::backup::folder(core);
            let _ = std::fs::create_dir_all(&d);
            crate::platform::open_path(core, &d.to_string_lossy());
            Value::Null
        }

        /* ---------- Window and system ---------- */
        // The mini player on (true) or off (false); returns whether it is on now (see platform::set_mini)
        "app:mini" => json!(crate::platform::set_mini(core, crate::util::truthy(arg(a, 0)))),
        "menu:labels" => {
            crate::platform::set_menu_labels(core, arg(a, 0));
            Value::Null
        }
        // Playback state from the UI: keeps the computer awake while playing; the loaded episode is protected from the download rules
        "app:playing" => {
            let d = arg(a, 0);
            if d.is_object() {
                {
                    let mut m = lock(&core.misc);
                    m.playing = crate::util::truthy(&d["playing"]);
                    if let Some(e) = d["id"].as_i64() {
                        m.current_ep = e;
                    }
                }
                crate::platform::keep_awake(core);
                // (the tray icon shows the loaded episode, since 3.5.0)
                crate::platform::set_now_playing(core, d["title"].as_str().unwrap_or(""), crate::util::truthy(&d["playing"]));
            }
            Value::Null
        }
        "app:perf" => {
            let ms = arg_f(a, 1);
            if ms.is_finite() && ms > 0.0 {
                log::perf("ui", &arg_s(a, 0), ms as u128);
            }
            Value::Null
        }
        // Start-up marks of the UI: the work of the start (clean-up, update, synchronisation) begins only now (see lib.rs)
        "app:startup" => {
            let first = lock(&core.misc).start_ui.is_none();
            lock(&core.misc).start_ui = Some(arg(a, 0).clone());
            if first {
                crate::after_ui(core);
            }
            Value::Null
        }
        "app:show" => {
            core.show_window();
            Value::Null
        }
        "title:set" => {
            let t: String = arg_s(a, 0).chars().take(300).collect();
            if let Some(w) = core.app.get_webview_window("main") {
                let _ = w.set_title(if t.is_empty() { crate::core::APP_NAME } else { &t });
            }
            Value::Null
        }
        // Shows a system notification (the UI composes it in its language)
        "app:notify" => json!(crate::platform::notify(core, &arg_s(a, 0), &arg_s(a, 1))),
        "open:external" => {
            let u = arg_s(a, 0);
            if crate::feeds::is_web(&u) {
                crate::platform::open_path(core, &u);
            }
            Value::Null
        }

        /* ---------- Settings ---------- */
        "settings:get" => core.public_settings(),
        // After a change the color scheme and the download parallelism are applied immediately
        "settings:set" => {
            let p = arg(a, 0).clone();
            core.set_settings(&p, None);
            crate::platform::apply_theme(core);
            crate::downloads::pump(core);
            if p.as_object().is_some_and(|m| m.keys().any(|k| k.starts_with("dl") || k.starts_with("autoDelete"))) {
                crate::downloads::schedule_rules(core);
            }
            core.public_settings()
        }
        // Choose the download folder via the system dialog; the folder must be writable
        "settings:pickDir" => match crate::platform::pick_folder(core, &arg_s(a, 0), Some(core.dl_dir())).await {
            None => json!({ "canceled": true }),
            Some(d) => {
                if std::fs::create_dir_all(&d).is_err() || !crate::util::writable(&d) {
                    json!({ "error": true })
                } else {
                    core.set_settings(&json!({ "downloadDir": d.to_string_lossy() }), None);
                    json!({ "settings": core.public_settings() })
                }
            }
        },

        /* ---------- Synchronisation ---------- */
        "sync:candidates" => core.sync.candidates().await,
        "sync:settings" => {
            core.set_settings(&json!({ "syncSettings": arg_b(a, 0) }), None);
            core.public_settings()
        }
        "sync:choose" => core.sync.choose(core, arg(a, 0), &arg_s(a, 1)).await,
        "sync:off" => core.sync.folder_off(core).await,
        "sync:now" => core.sync.folder_now(core).await,
        "sync:status" => core.sync.folder.status(),
        "gp:set" => core.sync.gp_set(core, arg(a, 0)).await,
        "gp:now" => core.sync.gp.run(core).await,
        "gp:status" => core.sync.gp.status(),
        "wp:connect" => core.sync.wp_connect(core, arg(a, 0)).await,
        "wp:repass" => core.sync.wp_repass(core, &arg_s(a, 0)).await,
        "wp:off" => core.sync.wp_off(core).await,
        "wp:now" => core.sync.wp_now(core).await,
        "wp:status" => core.sync.wp_public(),

        _ => anyhow::bail!("Unknown channel: {ch}"),
    })
}
