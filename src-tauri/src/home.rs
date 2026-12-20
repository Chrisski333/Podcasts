//! 'Recommendations' view: builds the personal sections of the start page from the library and the listening history (table listen_log).
//!
//! Every episode appears in at most one section (the sections are filled in the order below, each one skips episodes already shown), empty
//! sections are left out. Order:
//!   continue    started, unfinished episodes
//!   queue       the next episodes of the queue ('Up next')
//!   series      next episode in a podcast heard in order: the one after the episode heard last (by episode number, otherwise by date)
//!   favorites   new episodes of the podcasts listened to most in the last 30 days (without the podcasts of 'series')
//!   forgotten   new episodes of podcasts that were listened to before but not in the last 30 days
//!   category    one section per most listened category (up to 3, listening of the last 90 days): new episodes of the other subscribed
//!               podcasts in that category (the favorites are left out - the section is meant to point to more of the same kind)
//!   language    one section per language - only if the subscriptions span several languages and only for languages with at least
//!               MIN_LANG_SHOWS podcasts: the newest episodes in that language, ranked by the listening habits (podcast, categories, age);
//!               like the categories without the favorites
//!   offline     downloaded, unplayed episodes
//!   short       unplayed episodes under 20 minutes
//!   long        unplayed episodes over an hour (walks, train rides)
//!   newSubs     only without a listening history (no favorites yet): the newest episodes of all subscriptions
//!
//! q / fields: search of the view (see db::search_cond); every section then only contains matching episodes. Runs on one of the read-only
//! database connections, so the program never waits for it.

use crate::core::now_ms;
use crate::db::{LIGHT, cats_of, i, rows, s, search_cond};
use anyhow::Result;
use rusqlite::Connection;
use rusqlite::types::Value as SqlValue;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// Episodes per section
const ROW: usize = 12;
/// At most this many episodes of one podcast per section (except continue, queue, offline)
const PER_SHOW: usize = 2;
/// A language gets its own section only with at least this many subscribed podcasts
const MIN_LANG_SHOWS: i64 = 5;
const D: i64 = 86_400_000;
/// Limits of 'short' and 'long' in seconds
const SHORT: i64 = 20 * 60;
const LONG: i64 = 60 * 60;
/// Unplayed and not started (started ones are in 'continue')
const FRESH: &str = "s.subscribed = 1 AND e.played = 0 AND e.position <= 5";

/// Builder of the sections: the search condition and the episodes already used
struct Ctx<'a> {
    c: &'a Connection,
    /// ' AND <search condition>' (or '') and its parameters, appended to every episode query
    sw: String,
    sp: Vec<SqlValue>,
    used: HashSet<i64>,
    sections: Vec<Value>,
}

impl Ctx<'_> {
    /// Runs an episode query: SELECT <LIGHT>, season, episode_no FROM episodes e JOIN shows s ... <tail>; `{sw}` in the tail is replaced by
    /// the search condition, whose parameters follow the given ones
    fn eps(&self, tail: &str, p: Vec<SqlValue>) -> Result<Vec<Value>> {
        let sql = format!("SELECT {LIGHT}, e.season, e.episode_no FROM episodes e JOIN shows s ON s.id = e.show_id {}", tail.replace("{sw}", &self.sw));
        let mut all = p;
        all.extend(self.sp.iter().cloned());
        rows(self.c, &sql, rusqlite::params_from_iter(all))
    }

    /// Takes up to ROW episodes that were not shown yet; per_show (if > 0) limits the episodes of one podcast
    fn take(&mut self, list: Vec<Value>, per_show: usize) -> Vec<Value> {
        let mut out = vec![];
        let mut count: HashMap<i64, usize> = HashMap::new();
        for r in list {
            let (id, show) = (i(&r, "id"), i(&r, "show_id"));
            if self.used.contains(&id) || (per_show > 0 && count.get(&show).copied().unwrap_or(0) >= per_show) {
                continue;
            }
            self.used.insert(id);
            *count.entry(show).or_default() += 1;
            out.push(r);
            if out.len() >= ROW {
                break;
            }
        }
        out
    }

    /// Adds a section if it has episodes; `extra`: additional fields (cat, lang)
    fn add(&mut self, key: &str, items: Vec<Value>, extra: Option<(&str, Value)>) {
        if items.is_empty() {
            return;
        }
        let mut sec = json!({ "key": key, "items": items });
        if let Some((k, v)) = extra {
            sec[k] = v;
        }
        self.sections.push(sec);
    }
}

/// A list of ids as SQL placeholders '?,?,?' and parameters
fn id_params(ids: &[i64]) -> (String, Vec<SqlValue>) {
    (vec!["?"; ids.len()].join(","), ids.iter().map(|x| SqlValue::Integer(*x)).collect())
}

/// Builds the sections (see the top of this file). opts = { q, fields }
pub fn build(c: &Connection, opts: &Value) -> Result<Vec<Value>> {
    let now = now_ms();
    let (sw, sp) = match search_cond(opts["q"].as_str().unwrap_or(""), &opts["fields"]) {
        Some((sql, p)) => (format!(" AND {sql}"), p),
        None => (String::new(), vec![]),
    };
    let mut x = Ctx { c, sw, sp, used: HashSet::new(), sections: vec![] };

    // (without the episodes hidden with 'Don't show again' - until they are heard again: last_played is then newer than cont_hide)
    let l = x.eps("WHERE e.position > 5 AND e.played = 0 AND COALESCE(e.last_played, 0) > e.cont_hide{sw} ORDER BY e.last_played DESC LIMIT 50", vec![])?;
    let t = x.take(l, 0);
    x.add("continue", t, None);
    let l = x.eps("JOIN queue qu ON qu.episode_id = e.id WHERE 1{sw} ORDER BY qu.ord LIMIT 40", vec![])?;
    let t = x.take(l, 0);
    x.add("queue", t, None);

    // Listening affinity per podcast: seconds of the last 90 days, the last 30 days count double (aff); recent = seconds of the last 30
    // days only (for the favorites)
    let (mut aff, mut recent): (HashMap<i64, f64>, HashMap<i64, f64>) = Default::default();
    let d30 = crate::util::day_before(30);
    for r in rows(c, "SELECT show_id, day, SUM(seconds) AS s FROM listen_log WHERE day >= ? GROUP BY show_id, day", [crate::util::day_before(90)])? {
        let secs = r["s"].as_f64().unwrap_or(0.0);
        let is_recent = s(&r, "day") >= d30.as_str();
        *aff.entry(i(&r, "show_id")).or_default() += secs * if is_recent { 2.0 } else { 1.0 };
        if is_recent {
            *recent.entry(i(&r, "show_id")).or_default() += secs;
        }
    }
    let subs = rows(c, "SELECT id, language, cats FROM shows WHERE subscribed = 1", [])?;
    let sub_ids: HashSet<i64> = subs.iter().map(|r| i(r, "id")).collect();
    aff.retain(|k, _| sub_ids.contains(k));
    recent.retain(|k, _| sub_ids.contains(k));

    // Time of the last listening per subscribed podcast - one query over the index idx_ep_heard
    let heard: Vec<(i64, i64)> = rows(
        c,
        "SELECT e.show_id, MAX(e.last_played) AS lp FROM episodes e JOIN shows s ON s.id = e.show_id
         WHERE s.subscribed = 1 AND e.last_played IS NOT NULL GROUP BY e.show_id",
        [],
    )?
    .iter()
    .map(|r| (i(r, "show_id"), i(r, "lp")))
    .collect();
    // Next episode in podcasts heard in order: the episode heard last per podcast (last 60 days); if it was finished, the following one
    let mut last: Vec<(i64, i64)> = heard.iter().filter(|(_, lp)| *lp >= now - 60 * D).copied().collect();
    last.sort_by_key(|x| std::cmp::Reverse(x.1));
    last.truncate(30);
    let (mut series, mut series_shows) = (vec![], HashSet::new());
    for (show, lp) in last {
        let Some(l) = crate::db::row(c, "SELECT show_id, id, played, season, episode_no, pub_date FROM episodes WHERE show_id = ? AND last_played = ? LIMIT 1", [show, lp])? else {
            continue;
        };
        if i(&l, "played") == 0 {
            continue; // still in progress: it is in 'continue'
        }
        let next = if i(&l, "episode_no") != 0 {
            let season = i(&l, "season");
            x.eps(
                &format!(
                    "WHERE e.show_id = ? AND {FRESH} AND e.episode_no IS NOT NULL AND (COALESCE(e.season, 0) > ? OR (COALESCE(e.season, 0) = ? AND e.episode_no > ?)){{sw}}
                     ORDER BY COALESCE(e.season, 0), e.episode_no LIMIT 1"
                ),
                vec![SqlValue::Integer(show), SqlValue::Integer(season), SqlValue::Integer(season), SqlValue::Integer(i(&l, "episode_no"))],
            )?
        } else {
            x.eps(
                &format!("WHERE e.show_id = ? AND {FRESH} AND e.pub_date > ?{{sw}} ORDER BY e.pub_date ASC LIMIT 1"),
                vec![SqlValue::Integer(show), SqlValue::Integer(i(&l, "pub_date"))],
            )?
        };
        if !next.is_empty() {
            series_shows.insert(show);
        }
        series.extend(next);
    }
    let t = x.take(series, 1);
    x.add("series", t, None);

    // Favorites: the podcasts with the most listening in the last 30 days (at least 5 minutes), their new episodes of the last 30 days.
    // Podcasts heard in order (series) are left out: there the next episode matters, not the newest.
    let mut fav: Vec<(i64, f64)> = recent.iter().filter(|(id, sec)| **sec >= 300.0 && !series_shows.contains(*id)).map(|(a, b)| (*a, *b)).collect();
    fav.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let favs: Vec<i64> = fav.into_iter().take(10).map(|(id, _)| id).collect();
    if !favs.is_empty() {
        let (ph, mut p) = id_params(&favs);
        p.insert(0, SqlValue::Integer(now - 30 * D));
        let l = x.eps(&format!("WHERE {FRESH} AND e.pub_date >= ? AND e.show_id IN ({ph}){{sw}} ORDER BY e.pub_date DESC LIMIT 200"), p)?;
        let t = x.take(l, PER_SHOW);
        x.add("favorites", t, None);
    }

    // Podcasts listened to before, but not in the last 30 days, that have new episodes (the newest one each)
    let long_ago: Vec<i64> = heard.iter().filter(|(_, lp)| *lp < now - 30 * D).map(|(id, _)| *id).collect();
    if !long_ago.is_empty() {
        let (ph, mut p) = id_params(&long_ago);
        p.insert(0, SqlValue::Integer(now - 30 * D));
        let l = x.eps(&format!("WHERE {FRESH} AND e.pub_date >= ? AND e.show_id IN ({ph}){{sw}} ORDER BY e.pub_date DESC LIMIT 200"), p)?;
        let t = x.take(l, 1);
        x.add("forgotten", t, None);
    }

    // Most listened categories (at least 30 minutes): new episodes of the last 30 days in each of the top 3
    let cats_by_id: HashMap<i64, Vec<String>> = subs.iter().map(|r| (i(r, "id"), cats_of(s(r, "cats")))).collect();
    let mut cat_aff: HashMap<String, f64> = HashMap::new();
    for (id, cats) in &cats_by_id {
        if let Some(a) = aff.get(id) {
            for c in cats {
                *cat_aff.entry(c.clone()).or_default() += a;
            }
        }
    }
    let mut top_cats: Vec<(String, f64)> = cat_aff.iter().filter(|(_, v)| **v >= 1800.0).map(|(a, b)| (a.clone(), *b)).collect();
    top_cats.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
    top_cats.truncate(3);
    let skip: HashSet<i64> = favs.iter().copied().chain(series_shows.iter().copied()).collect();
    for (cat, _) in top_cats {
        let l = x.eps(
            &format!("WHERE {FRESH} AND e.pub_date >= ? AND EXISTS (SELECT 1 FROM json_each(s.cats) WHERE value = ?){{sw}} ORDER BY e.pub_date DESC LIMIT 200"),
            vec![SqlValue::Integer(now - 30 * D), SqlValue::Text(cat.clone())],
        )?;
        let l = l.into_iter().filter(|r| !skip.contains(&i(r, "show_id"))).collect();
        let t = x.take(l, PER_SHOW);
        x.add("category", t, Some(("cat", json!(cat))));
    }

    // Languages: only with subscriptions in several languages, a section per language with at least MIN_LANG_SHOWS podcasts. Ranking of
    // the episodes of the last 14 days: affinity of the podcast (0..2) + affinity of its categories (0..1) + freshness (0..1)
    let mut by_lang: HashMap<String, i64> = HashMap::new();
    for r in &subs {
        let l = s(r, "language");
        if !l.is_empty() {
            *by_lang.entry(l.to_string()).or_default() += 1;
        }
    }
    if by_lang.len() >= 2 {
        let max_aff = aff.values().copied().fold(1.0, f64::max);
        let max_cat = cat_aff.values().copied().fold(1.0, f64::max);
        let mut langs: Vec<(String, i64)> = by_lang.into_iter().filter(|(_, n)| *n >= MIN_LANG_SHOWS).collect();
        langs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        for (lang, _) in langs {
            let l = x.eps(
                &format!("WHERE {FRESH} AND e.pub_date >= ? AND s.language = ?{{sw}} ORDER BY e.pub_date DESC LIMIT 300"),
                vec![SqlValue::Integer(now - 14 * D), SqlValue::Text(lang.clone())],
            )?;
            let score = |r: &Value| {
                let id = i(r, "show_id");
                let cat = cats_by_id.get(&id).map(|cs| cs.iter().map(|c| cat_aff.get(c).copied().unwrap_or(0.0)).fold(0.0, f64::max)).unwrap_or(0.0);
                2.0 * aff.get(&id).copied().unwrap_or(0.0) / max_aff + cat / max_cat + (1.0 - (now - i(r, "pub_date")) as f64 / (14 * D) as f64).max(0.0)
            };
            let mut scored: Vec<(f64, Value)> = l.into_iter().filter(|r| !skip.contains(&i(r, "show_id"))).map(|r| (score(&r), r)).collect();
            scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            let t = x.take(scored.into_iter().map(|(_, r)| r).collect(), PER_SHOW);
            x.add("language", t, Some(("lang", json!(lang))));
        }
    }

    let l = x.eps("WHERE e.dl_state = 'done' AND e.played = 0{sw} ORDER BY e.dl_at DESC LIMIT 100", vec![])?;
    let t = x.take(l, 0);
    x.add("offline", t, None);
    let l = x.eps(
        &format!("WHERE {FRESH} AND e.duration BETWEEN 60 AND ? AND e.pub_date >= ?{{sw}} ORDER BY e.pub_date DESC LIMIT 200"),
        vec![SqlValue::Integer(SHORT), SqlValue::Integer(now - 90 * D)],
    )?;
    let t = x.take(l, PER_SHOW);
    x.add("short", t, None);
    let l = x.eps(
        &format!("WHERE {FRESH} AND e.duration >= ? AND e.pub_date >= ?{{sw}} ORDER BY e.pub_date DESC LIMIT 200"),
        vec![SqlValue::Integer(LONG), SqlValue::Integer(now - 90 * D)],
    )?;
    let t = x.take(l, PER_SHOW);
    x.add("long", t, None);

    // Without a listening history: the newest episodes of all subscriptions as a start
    if favs.is_empty() {
        let l = x.eps(&format!("WHERE {FRESH}{{sw}} ORDER BY e.pub_date DESC LIMIT 200"), vec![])?;
        let t = x.take(l, PER_SHOW);
        x.add("newSubs", t, None);
    }
    Ok(x.sections)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::exec;

    /// 'Don't show again' in 'Continue listening': hidden until the episode is heard again; an old database gets the column (migration)
    #[test]
    fn continue_hide() {
        let dir = std::env::temp_dir().join(format!("podcasts-home-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("h.db");
        // a database of version 3.0.0: the current schema without the column cont_hide (and its trigger)
        {
            drop(crate::db::Db::open(&file).unwrap());
            let c = Connection::open(&file).unwrap();
            c.execute_batch("DROP TRIGGER sync_episodes_cont_hide; ALTER TABLE episodes DROP COLUMN cont_hide;").unwrap();
        }
        let db = crate::db::Db::open(&file).unwrap();
        let cont = |db: &crate::db::Db| -> Vec<i64> {
            db.r(|c| build(c, &json!({}))).unwrap().iter().filter(|s| s["key"] == "continue").flat_map(|s| s["items"].as_array().unwrap().iter().map(|e| e["id"].as_i64().unwrap()).collect::<Vec<_>>()).collect()
        };
        db.w(|c| {
            exec(c, "INSERT INTO shows(id, feed_url, title, subscribed, added_at) VALUES(1, 'https://x.org/feed', 'X', 1, 1)", [])?;
            exec(c, "INSERT INTO episodes(id, show_id, guid, title, audio_url, pub_date, duration, position, last_played) VALUES(7, 1, 'g', 't', 'https://x.org/a.mp3', 1, 1800, 120, 1000)", [])?;
            Ok(())
        })
        .unwrap();
        assert_eq!(cont(&db), vec![7]);
        db.w(|c| exec(c, "UPDATE episodes SET cont_hide = MAX(COALESCE(last_played, 0), 1) WHERE id=7", [])).unwrap();
        assert!(cont(&db).is_empty(), "hidden");
        // heard again (and again not finished): back in the section
        db.w(|c| exec(c, "UPDATE episodes SET position=300, last_played=2000 WHERE id=7", [])).unwrap();
        assert_eq!(cont(&db), vec![7]);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
