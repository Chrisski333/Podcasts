//! Own chapters (since 3.5.5): the user sets chapters in episodes that have none from the podcast - talks without chapter marks, audio
//! books on this device (see local.rs) - names, renames and deletes them.
//!
//! - Stored in episodes.my_chapters as JSON [[start in seconds, title]] (sorted, '' = none) and synchronised across devices like the notes
//!   (my_ch_ts, the newest list wins; see sync.rs). Chapters of local podcasts stay on the device, like everything about local podcasts.
//! - extras::chapters returns them before everything else, marked 'own'. They are offered for episodes without chapters of their own or
//!   with a table of contents made from the transcript (toc.rs): the first own chapter then starts from that table, so its sections can be
//!   renamed and corrected instead of typed anew (that choice is made in the UI).
//! - Export: the chapters an episode shows (own, from the podcast or made from the transcript) as a chapter file of Podcasting 2.0
//!   (JSON, { version: '1.2.0', chapters: [{ startTime, title }] }) - for podcasters, or to keep them.

use crate::core::Core;
use anyhow::Result;
use serde_json::{Value, json};
use std::sync::Arc;

/// Most own chapters per episode, longest title
const MAX_CHAPTERS: usize = 500;
const MAX_TITLE: usize = 200;

/// Cleans a list from the UI or from another device: [[start, title]] or [{ start, title }] -> sorted, starts >= 0 and at least one second
/// apart (the later one of two too close chapters is dropped), titles trimmed and shortened; at most MAX_CHAPTERS
pub fn clean(v: &Value) -> Vec<(f64, String)> {
    let mut out: Vec<(f64, String)> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let (start, title) = if let Some(a) = c.as_array() {
                (a.first()?.as_f64()?, a.get(1).and_then(Value::as_str).unwrap_or(""))
            } else {
                (c["start"].as_f64()?, c["title"].as_str().unwrap_or(""))
            };
            if !start.is_finite() || start < 0.0 {
                return None;
            }
            let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_TITLE).collect();
            Some(((start * 10.0).round() / 10.0, title))
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut kept: Vec<(f64, String)> = vec![];
    for c in out {
        if kept.last().is_none_or(|l| c.0 - l.0 >= 1.0) {
            kept.push(c);
        }
    }
    kept.truncate(MAX_CHAPTERS);
    kept
}

/// The stored text of a list ('' for none)
pub fn to_text(list: &[(f64, String)]) -> String {
    if list.is_empty() { String::new() } else { json!(list.iter().map(|(s, t)| json!([s, t])).collect::<Vec<_>>()).to_string() }
}

/// The own chapters of a stored text in the form of extras::chapters (marked 'own'); [] for none
pub fn as_chapters(text: &str) -> Vec<Value> {
    if text.is_empty() {
        return vec![];
    }
    let v = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
    clean(&v).into_iter().map(|(start, title)| json!({ "start": start, "title": title, "url": null, "img": null, "own": true })).collect()
}

/// Stores the own chapters of an episode (an empty list removes them); returns the list as the UI gets it
pub async fn set(core: &Arc<Core>, id: i64, list: &Value) -> Result<Value> {
    let text = to_text(&clean(list));
    let t2 = text.clone();
    core.db.write(move |c| crate::db::exec(c, "UPDATE episodes SET my_chapters=? WHERE id=?", rusqlite::params![t2, id])).await?;
    core.data_changed("eps");
    Ok(json!(as_chapters(&text)))
}

/// The chapter file of Podcasting 2.0 for a list of chapters (as extras::chapters gives them)
pub fn chapter_file(chs: &[Value]) -> String {
    let list: Vec<Value> = chs
        .iter()
        .map(|c| {
            let mut o = json!({ "startTime": c["start"].as_f64().unwrap_or(0.0), "title": c["title"].as_str().unwrap_or("") });
            for k in ["url", "img"] {
                if let Some(u) = c[k].as_str().filter(|u| u.starts_with("http")) {
                    o[k] = json!(u);
                }
            }
            o
        })
        .collect();
    serde_json::to_string_pretty(&json!({ "version": "1.2.0", "chapters": list })).unwrap_or_default()
}

/// Saves the chapters of an episode as a chapter file (Save dialog; iOS: Files app, folder 'Chapters') -> { name } / { n: 0 } / null
pub async fn export(core: &Arc<Core>, id: i64) -> Result<Value> {
    let chs = crate::extras::chapters(core, id).await;
    if chs.is_empty() {
        return Ok(json!({ "n": 0 }));
    }
    let names = core
        .db
        .read(move |c| crate::db::row(c, "SELECT e.title, s.title AS show_title FROM episodes e JOIN shows s ON s.id=e.show_id WHERE e.id=?", [id]))
        .await?
        .unwrap_or(Value::Null);
    let base = format!("{} - {}", crate::db::s(&names, "show_title"), crate::db::s(&names, "title"));
    let clean_name: String = base.chars().map(|ch| if "\\/:*?\"<>|".contains(ch) || ch.is_control() { '_' } else { ch }).collect();
    let clean_name: String = clean_name.trim().trim_matches('.').chars().take(120).collect();
    let file = format!("{} (chapters).json", if clean_name.is_empty() { "Episode" } else { clean_name.as_str() });
    Ok(match crate::platform::save_bytes(core, "", None, &file, ("JSON", &["json"]), chapter_file(&chs).into_bytes(), Some("Chapters")).await? {
        Some(f) => json!({ "name": f, "n": chs.len() }),
        None => Value::Null,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleaning() {
        let v = json!([[600.04, "  Second\n part "], { "start": 0, "title": "Intro" }, [600.5, "too close"], [-3, "negative"], ["x", "bad"], [1200, ""]]);
        let c = clean(&v);
        assert_eq!(c, vec![(0.0, "Intro".to_string()), (600.0, "Second part".to_string()), (1200.0, String::new())]);
        let text = to_text(&c);
        let back = as_chapters(&text);
        assert_eq!(back.len(), 3);
        assert_eq!(back[1]["title"], "Second part");
        assert_eq!(back[1]["own"], true);
        assert_eq!(to_text(&[]), "");
        assert!(as_chapters("").is_empty() && as_chapters("not json").is_empty());
        let long = "x".repeat(300);
        assert_eq!(clean(&json!([[1, long]]))[0].1.len(), MAX_TITLE);
    }

    #[test]
    fn podcasting_chapter_file() {
        let f = chapter_file(&[json!({ "start": 0.0, "title": "A", "url": null, "img": null }),
            json!({ "start": 61.5, "title": "B", "url": "https://x.org", "img": "local:/a.png" })]);
        let v: Value = serde_json::from_str(&f).unwrap();
        assert_eq!(v["version"], "1.2.0");
        assert_eq!(v["chapters"][1], json!({ "startTime": 61.5, "title": "B", "url": "https://x.org" }));
    }
}
