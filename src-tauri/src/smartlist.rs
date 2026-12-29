//! Smart playlists: playlists that fill themselves by rules instead of holding chosen episodes.
//!
//! A playlist is smart when its column `rules` holds a rule set (JSON; NULL = an ordinary playlist with its episodes in playlist_items).
//! Only the rules are stored, never the episodes: every time the list is shown, counted or played, the rules are turned into an SQL
//! condition (see [`cond`]) - so the list is always up to date. The rules are built only from fixed SQL pieces; every value of the user
//! goes in as a parameter, never as SQL text.
//!
//! The rule set (normalised by [`clean`]):
//!   { "match": "all" | "any",           all conditions must apply, or one is enough
//!     "conds": [ condition, ... ],      at most MAX_CONDS
//!     "sort":  "newest" | "oldest" | "shortest" | "longest" | "show",
//!     "limit": 0..=MAX_LIMIT }           highest number of episodes (0 = no limit)
//! A condition is { "k": kind, "v": value }:
//!   shows       ["feed address", ...]   episodes of these podcasts (by feed address, the same on every device)
//!   cats        ["category", ...]       podcasts with one of these categories
//!   langs       ["de", ...]             podcasts in one of these languages
//!   state       "unplayed" | "played" | "started" | "new"   (started = begun, not finished; new = not begun)
//!   downloaded  true | false
//!   saved       true | false
//!   minDur      minutes                 at least this long (episodes of unknown length do not count)
//!   maxDur      minutes                 at most this long (episodes of unknown length do not count)
//!   age         days                    published in the last N days
//!   text        "words"                 the title contains this text
//!   rating      1..5                    rated with at least this many stars (since 3.4.0)
//!   groups      ["News", ...]           the podcast is in one of these own groups (since 3.4.1, see groups.rs)
//!   note        true / false            the episode has an own note (since 3.4.1)
//! Only episodes of subscribed podcasts are taken. Smart playlists are synchronised across devices with their rules (see sync.rs) and
//! are part of backups like every playlist.

use crate::core::now_ms;
use crate::db::{like, row, s};
use anyhow::Result;
use rusqlite::Connection;
use rusqlite::types::Value as SqlValue;
use serde_json::{Value, json};

/// Highest number of conditions of a rule set
pub const MAX_CONDS: usize = 20;
/// Highest value of 'limit'
pub const MAX_LIMIT: i64 = 1000;
/// Highest number of entries of a list condition (shows, cats, langs)
const MAX_LIST: usize = 200;

/// Text of a JSON value, trimmed and at most `max` characters
fn text(v: &Value, max: usize) -> Option<String> {
    let t: String = v.as_str()?.trim().chars().take(max).collect();
    (!t.is_empty()).then_some(t)
}
/// Whole positive number of a JSON value, at most `max`
fn num(v: &Value, max: i64) -> Option<i64> {
    let n = v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))?;
    (n > 0).then_some(n.min(max))
}

/// Checks and normalises a rule set from the UI or from another device: unknown kinds and invalid values are dropped. Returns None if
/// `v` is no rule set at all (not an object).
pub fn clean(v: &Value) -> Option<Value> {
    if !v.is_object() {
        return None;
    }
    let mut conds = vec![];
    for c in v["conds"].as_array().into_iter().flatten().take(MAX_CONDS) {
        let k = s(c, "k");
        let val = &c["v"];
        let out = match k {
            "shows" | "cats" | "langs" => {
                let mut l: Vec<String> = vec![];
                for x in val.as_array().into_iter().flatten().take(MAX_LIST) {
                    if let Some(t) = text(x, 2000).filter(|t| !l.contains(t)) {
                        l.push(t);
                    }
                }
                (!l.is_empty()).then(|| json!(l))
            }
            "state" => val.as_str().filter(|x| matches!(*x, "unplayed" | "played" | "started" | "new")).map(|x| json!(x)),
            "downloaded" | "saved" => val.as_bool().map(|b| json!(b)),
            "minDur" | "maxDur" => num(val, 24 * 60).map(|n| json!(n)),
            "age" => num(val, 3650).map(|n| json!(n)),
            "rating" => num(val, 5).map(|n| json!(n)),
            "groups" => Some(crate::groups::clean(&crate::groups::names_of(val))).filter(|g| !g.is_empty()).map(|g| json!(g)),
            "note" => val.as_bool().map(|b| json!(b)),
            "text" => text(val, 200).map(|t| json!(t)),
            _ => None,
        };
        if let Some(out) = out {
            conds.push(json!({ "k": k, "v": out }));
        }
    }
    let sort = match s(v, "sort") {
        x @ ("oldest" | "shortest" | "longest" | "show") => x,
        _ => "newest",
    };
    Some(json!({
        "match": if s(v, "match") == "any" { "any" } else { "all" },
        "conds": conds,
        "sort": sort,
        "limit": num(&v["limit"], MAX_LIMIT).unwrap_or(0),
    }))
}

/// The SQL of a rule set: (condition, its parameters, sort order, limit or -1). The condition works on `episodes e JOIN shows s`.
pub fn cond(rules: &Value) -> (String, Vec<SqlValue>, String, i64) {
    let mut parts: Vec<String> = vec![];
    let mut p: Vec<SqlValue> = vec![];
    let qs = |n: usize| vec!["?"; n].join(",");
    for c in rules["conds"].as_array().into_iter().flatten() {
        let v = &c["v"];
        let list = || -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() };
        match s(c, "k") {
            "shows" => {
                let l = list();
                parts.push(format!("s.feed_url IN ({})", qs(l.len())));
                p.extend(l.into_iter().map(SqlValue::Text));
            }
            "cats" => {
                let l = list();
                parts.push(format!("EXISTS (SELECT 1 FROM json_each(s.cats) WHERE value IN ({}))", qs(l.len())));
                p.extend(l.into_iter().map(SqlValue::Text));
            }
            "langs" => {
                let l = list();
                parts.push(format!("s.language IN ({})", qs(l.len())));
                p.extend(l.into_iter().map(SqlValue::Text));
            }
            "state" => parts.push(
                match v.as_str().unwrap_or("") {
                    "played" => "e.played = 1",
                    "started" => "(e.played = 0 AND e.position > 0)",
                    "new" => "(e.played = 0 AND e.position <= 0)",
                    _ => "e.played = 0",
                }
                .into(),
            ),
            "downloaded" => parts.push(if v.as_bool() == Some(true) { "e.dl_state = 'done'" } else { "(e.dl_state IS NULL OR e.dl_state <> 'done')" }.into()),
            "saved" => parts.push(if v.as_bool() == Some(true) { "e.saved = 1" } else { "e.saved = 0" }.into()),
            "minDur" => {
                parts.push("e.duration >= ?".into());
                p.push(SqlValue::Integer(v.as_i64().unwrap_or(0) * 60));
            }
            "maxDur" => {
                parts.push("(e.duration > 0 AND e.duration <= ?)".into());
                p.push(SqlValue::Integer(v.as_i64().unwrap_or(0) * 60));
            }
            "age" => {
                parts.push("e.pub_date >= ?".into());
                p.push(SqlValue::Integer(now_ms() - v.as_i64().unwrap_or(0) * 86_400_000));
            }
            "groups" => {
                let g = crate::groups::names_of(v);
                if g.is_empty() {
                    parts.push("0".into());
                } else {
                    parts.push(format!("EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(s.groups) THEN s.groups ELSE '[]' END) WHERE value IN ({}))", vec!["?"; g.len()].join(",")));
                    p.extend(g.into_iter().map(SqlValue::Text));
                }
            }
            "note" => parts.push(if v.as_bool() == Some(true) { "e.note <> ''" } else { "e.note = ''" }.into()),
            "rating" => {
                parts.push("e.rating >= ?".into());
                p.push(SqlValue::Integer(v.as_i64().unwrap_or(1)));
            }
            "text" => {
                parts.push("e.title LIKE ? ESCAPE '\\'".into());
                p.push(SqlValue::Text(like(v.as_str().unwrap_or(""))));
            }
            _ => {}
        }
    }
    let joined = if parts.is_empty() {
        "1".to_string()
    } else if s(rules, "match") == "any" {
        format!("({})", parts.join(" OR "))
    } else {
        parts.join(" AND ")
    };
    let order = match s(rules, "sort") {
        "oldest" => "e.pub_date ASC, e.id ASC",
        "shortest" => "(e.duration = 0), e.duration ASC, e.pub_date DESC, e.id DESC",
        "longest" => "e.duration DESC, e.pub_date DESC, e.id DESC",
        "show" => "s.title COLLATE NOCASE, e.pub_date DESC, e.id DESC",
        _ => "e.pub_date DESC, e.id DESC",
    };
    let limit = rules["limit"].as_i64().filter(|n| *n > 0).unwrap_or(-1);
    (format!("s.subscribed = 1 AND {joined}"), p, order.into(), limit)
}

/// The rules of a playlist (None = an ordinary playlist, or no such playlist)
pub fn rules_of(c: &Connection, id: i64) -> Result<Option<Value>> {
    let r = row(c, "SELECT rules FROM playlists WHERE id=?", [id])?;
    Ok(r.and_then(|r| r["rules"].as_str().and_then(|t| serde_json::from_str::<Value>(t).ok())).and_then(|v| clean(&v)))
}

/// A view description of the kind 'playlist' for a smart playlist becomes the kind 'smart' with its rules (see db::scope); every other
/// description stays as it is
pub fn resolve(c: &Connection, sc: &Value) -> Result<Option<Value>> {
    if s(sc, "kind") != "playlist" {
        return Ok(None);
    }
    Ok(rules_of(c, crate::db::i(sc, "playlistId"))?.map(|r| {
        let mut sc = sc.clone();
        sc["kind"] = json!("smart");
        sc["rules"] = r;
        sc
    }))
}

/// The episodes of a rule set in their order (for playing it)
pub fn ids(c: &Connection, rules: &Value) -> Result<Vec<i64>> {
    let (w, p, order, limit) = cond(rules);
    crate::db::col(c, &format!("SELECT e.id FROM episodes e JOIN shows s ON s.id = e.show_id WHERE {w} ORDER BY {order} LIMIT {limit}"), rusqlite::params_from_iter(p))
}

/// Number and total length (seconds) of the episodes of a rule set, and the covers of their podcasts (most recent podcasts first, at
/// most 16, see playlist_covers in commands.rs)
pub fn summary(c: &Connection, rules: &Value) -> Result<(i64, i64, Vec<String>, bool)> {
    let (w, p, order, limit) = cond(rules);
    let inner = format!("SELECT e.id, e.show_id, e.duration, e.pub_date, e.image_url FROM episodes e JOIN shows s ON s.id = e.show_id WHERE {w} ORDER BY {order} LIMIT {limit}");
    let r = row(c, &format!("SELECT COUNT(*) AS n, COALESCE(SUM(duration), 0) AS secs FROM ({inner})"), rusqlite::params_from_iter(p.clone()))?;
    let (n, secs) = r.map(|r| (crate::db::i(&r, "n"), crate::db::i(&r, "secs"))).unwrap_or((0, 0));
    let imgs: Vec<String> = crate::db::rows(
        c,
        &format!(
            "SELECT COALESCE(s.image_url, MIN(x.image_url)) AS img FROM ({inner}) x JOIN shows s ON s.id = x.show_id GROUP BY s.id ORDER BY MAX(x.pub_date) DESC LIMIT 17"
        ),
        rusqlite::params_from_iter(p),
    )?
    .iter()
    .map(|r| s(r, "img").to_string())
    .collect();
    Ok(if imgs.len() > 16 { (n, secs, imgs[..15].to_vec(), true) } else { (n, secs, imgs, false) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_rules() {
        let r = clean(&json!({ "match": "any", "sort": "x", "limit": 5000, "conds": [
            { "k": "state", "v": "started" }, { "k": "state", "v": "bogus" }, { "k": "maxDur", "v": 30 }, { "k": "drop", "v": 1 },
            { "k": "shows", "v": ["https://a/f.xml", "https://a/f.xml", "", 3] }, { "k": "text", "v": "  " }, { "k": "saved", "v": false } ] }))
        .unwrap();
        assert_eq!(r, json!({ "match": "any", "sort": "newest", "limit": MAX_LIMIT, "conds": [
            { "k": "state", "v": "started" }, { "k": "maxDur", "v": 30 }, { "k": "shows", "v": ["https://a/f.xml"] }, { "k": "saved", "v": false } ] }));
        assert_eq!(clean(&json!(null)), None);
        let (w, p, order, limit) = cond(&r);
        assert_eq!(w, "s.subscribed = 1 AND ((e.played = 0 AND e.position > 0) OR (e.duration > 0 AND e.duration <= ?) OR s.feed_url IN (?) OR e.saved = 0)");
        assert_eq!(p.len(), 2);
        assert_eq!(order, "e.pub_date DESC, e.id DESC");
        assert_eq!(limit, MAX_LIMIT);
        let (w, p, _, limit) = cond(&clean(&json!({})).unwrap());
        assert_eq!((w.as_str(), p.len(), limit), ("s.subscribed = 1 AND 1", 0, -1));
    }
}
