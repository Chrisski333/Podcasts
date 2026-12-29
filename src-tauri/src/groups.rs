//! Groups of the subscribed podcasts (since 3.4.1): the user sorts podcasts into own groups such as "News" or "Kids". A podcast can be
//! in several groups. The groups are stored with the show (column shows.groups, a JSON array of names, and groups_ts, its time stamp
//! for the synchronisation - the newer list of a podcast wins, like its other settings). So a group exists as long as a podcast is in
//! it; renaming and deleting change the lists of all podcasts.
//!
//! The groups are used by the view 'Shows' (a row of group buttons and the show filter), the smart playlists (rule 'groups', see
//! smartlist.rs) and OPML: the export writes them in the attribute 'category' ("/News,/Kids"), the import takes them from there and from
//! folder outlines around the podcasts (see feedparse::parse_outlines).

use crate::db::{exec, rows, s};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

/// Longest name of a group and highest number of groups per podcast
const NAME_MAX: usize = 60;
const PER_SHOW: usize = 20;

/// A clean group name: spaces collapsed, no commas or slashes (the separators of the OPML attribute 'category'), at most NAME_MAX characters
pub fn clean_name(n: &str) -> String {
    let n: String = n.chars().map(|c| if c == ',' || c == '/' || c.is_control() { ' ' } else { c }).collect();
    n.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NAME_MAX).collect()
}

/// A clean list of names: cleaned, without empty ones and without repeats (ignoring case; the first spelling stays), at most PER_SHOW
pub fn clean(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for n in names.iter().map(|n| clean_name(n)).filter(|n| !n.is_empty()) {
        if !out.iter().any(|o| o.to_lowercase() == n.to_lowercase()) && out.len() < PER_SHOW {
            out.push(n);
        }
    }
    out
}

/// The names of a JSON value (array of strings; anything else counts as no groups)
pub fn names_of(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// The groups of a show as stored (text of the column)
pub fn parse(text: &str) -> Vec<String> {
    names_of(&serde_json::from_str(text).unwrap_or(Value::Null))
}

/// All groups of the subscribed podcasts with the number of podcasts in them, by name: [{ name, n }]
pub fn list(c: &Connection) -> Result<Value> {
    let r = rows(
        c,
        "SELECT j.value AS name, COUNT(*) AS n FROM shows s, json_each(s.groups) j WHERE s.subscribed = 1 AND json_valid(s.groups)
         GROUP BY j.value ORDER BY j.value COLLATE NOCASE",
        [],
    )?;
    Ok(json!(r))
}

/// Sets the groups of a show; returns the stored list
pub fn set(c: &Connection, show: i64, names: &[String]) -> Result<Vec<String>> {
    let g = clean(names);
    exec(c, "UPDATE shows SET groups=? WHERE id=?", params![json!(g).to_string(), show])?;
    Ok(g)
}

/// Changes the group `old` in every podcast: renamed to `new` (it merges with a group of that name), or removed if `new` is None.
/// Returns the number of changed podcasts.
pub fn change(c: &Connection, old: &str, new: Option<&str>) -> Result<usize> {
    let new = new.map(clean_name).filter(|n| !n.is_empty());
    let mut n = 0;
    for r in rows(c, "SELECT s.id, s.groups FROM shows s WHERE json_valid(s.groups) AND EXISTS (SELECT 1 FROM json_each(s.groups) WHERE value = ?)", [old])? {
        let list: Vec<String> = parse(s(&r, "groups")).into_iter().map(|g| if g == old { new.clone().unwrap_or_default() } else { g }).collect();
        set(c, crate::db::i(&r, "id"), &list)?;
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(clean_name("  News,  Politics/World "), "News Politics World");
        assert_eq!(clean(&["Kids".into(), "kids".into(), " ".into(), "Science".into()]), vec!["Kids", "Science"]);
        assert_eq!(parse("[\"A\",1,\"B\"]"), vec!["A", "B"]);
        assert!(parse("oops").is_empty());
    }

    #[test]
    fn rename_and_delete() -> Result<()> {
        let c = Connection::open_in_memory()?;
        c.execute_batch(
            "CREATE TABLE shows(id INTEGER PRIMARY KEY, subscribed INTEGER, groups TEXT NOT NULL DEFAULT '[]');
             INSERT INTO shows VALUES(1, 1, '[\"News\",\"Daily\"]'), (2, 1, '[\"Daily\"]'), (3, 0, '[\"Old\"]');",
        )?;
        assert_eq!(list(&c)?, json!([{ "name": "Daily", "n": 2 }, { "name": "News", "n": 1 }]));
        assert_eq!(change(&c, "Daily", Some("News"))?, 2);
        assert_eq!(list(&c)?, json!([{ "name": "News", "n": 2 }]), "merged");
        assert_eq!(change(&c, "News", None)?, 2);
        assert_eq!(list(&c)?, json!([]));
        Ok(())
    }
}
