//! Listening time planner (since 3.5.2): fills a time span the user has (e.g. "45 minutes on the way to work") with unplayed episodes of
//! the subscriptions, to add them to 'Up next' (see the window 'Plan listening time' in app.js).
//!
//! The candidates are the unplayed episodes of subscribed podcasts (optionally of one group, see groups.rs) with a known length - no
//! trailers, nothing already in 'Up next' and not the episode playing. Episodes already begun come first (they are what the user is in
//! the middle of), then the others in the chosen order: newest, oldest or shortest first. Going through them, an episode is taken if what
//! is left of it - at the playback speed - still fits into the remaining time (a greedy fill: a long episode that does not fit is skipped
//! and shorter ones after it may still fill the gap). At most 50 episodes.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::{Value, json};

/// How many candidates are looked at, and how many episodes a plan may have at most
const CANDIDATES: i64 = 2000;
const MAX_EPS: usize = 50;

/// Makes a plan. minutes = the time span, speed = playback speed, group = a group of podcasts ('' = all), order = 'new' | 'old' |
/// 'short', playing = the episode playing (left out). Returns { eps: [{ id, title, show_title, image_url, rest }], secs } - rest and secs
/// in seconds of listening time at that speed.
pub fn plan(c: &Connection, minutes: f64, speed: f64, group: &str, order: &str, playing: i64) -> Result<Value> {
    let budget = (minutes.clamp(1.0, 24.0 * 60.0)) * 60.0;
    let speed = if speed > 0.0 { speed } else { 1.0 };
    let sort = match order {
        "old" => "e.pub_date ASC",
        "short" => "(e.duration - e.position) ASC, e.pub_date DESC",
        _ => "e.pub_date DESC",
    };
    let sql = format!(
        "SELECT e.id, e.title, s.title AS show_title, COALESCE(e.image_url, s.image_url) AS image_url, MAX(e.duration - e.position, 0) AS rest
         FROM episodes e JOIN shows s ON s.id = e.show_id
         WHERE s.subscribed = 1 AND e.played = 0 AND e.duration > 0 AND e.duration - e.position > 5
           AND COALESCE(e.ep_type, '') <> 'trailer' AND e.id <> ?1
           AND NOT EXISTS (SELECT 1 FROM queue q WHERE q.episode_id = e.id)
           AND (?2 = '' OR (json_valid(s.groups) AND EXISTS (SELECT 1 FROM json_each(s.groups) WHERE value = ?2)))
         ORDER BY (e.position > 0) DESC, {sort} LIMIT ?3"
    );
    let cands = crate::db::rows(c, &sql, params![playing, group, CANDIDATES])?;
    let (mut left, mut out) = (budget, Vec::new());
    for mut e in cands {
        let rest = e["rest"].as_f64().unwrap_or(0.0) / speed;
        if rest <= left {
            left -= rest;
            e["rest"] = json!(rest.round());
            out.push(e);
            if out.len() >= MAX_EPS || left < 30.0 {
                break;
            }
        }
    }
    Ok(json!({ "eps": out, "secs": (budget - left).round() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_the_time() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("podcasts-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let d = crate::db::Db::open(&dir.join("t.db"))?;
        let r = d.w(|c| {
            c.execute_batch(
                "INSERT INTO shows(id, feed_url, title, subscribed, groups) VALUES (1, 'https://x/1', 'A', 1, '[\"News\"]'), (2, 'https://x/2', 'B', 1, '[]'),
                   (3, 'https://x/3', 'C', 0, '[]');
                 INSERT INTO episodes(id, show_id, guid, title, audio_url, duration, position, pub_date, played, ep_type) VALUES
                   (1, 1, 'a', 'long', 'u1', 3600, 0, 50, 0, 'full'),
                   (2, 1, 'b', 'begun', 'u2', 1200, 600, 10, 0, 'full'),
                   (3, 2, 'c', 'short new', 'u3', 900, 0, 40, 0, 'full'),
                   (4, 2, 'd', 'short old', 'u4', 600, 0, 20, 0, 'full'),
                   (5, 2, 'e', 'played', 'u5', 300, 0, 60, 1, 'full'),
                   (6, 2, 'f', 'trailer', 'u6', 60, 0, 70, 0, 'trailer'),
                   (7, 3, 'g', 'not subscribed', 'u7', 60, 0, 70, 0, 'full'),
                   (8, 2, 'h', 'queued', 'u8', 60, 0, 70, 0, 'full');
                 INSERT INTO queue(ord, episode_id) VALUES (1, 8);",
            )?;
            let ids = |v: &Value| v["eps"].as_array().unwrap().iter().map(|e| e["id"].as_i64().unwrap()).collect::<Vec<_>>();
            // 30 minutes: the begun one (10 min left), then the newest that fit (the hour-long one does not)
            let p = plan(c, 30.0, 1.0, "", "new", 0)?;
            assert_eq!(ids(&p), [2, 3]);
            assert_eq!(p["secs"], 1500.0);
            // at double speed more fits (the hour-long one still does not: 30 minutes of listening time)
            assert_eq!(ids(&plan(c, 30.0, 2.0, "", "new", 0)?), [2, 3, 4]);
            assert_eq!(ids(&plan(c, 30.0, 1.0, "", "short", 0)?), [2, 4]);
            assert_eq!(ids(&plan(c, 120.0, 1.0, "News", "old", 2)?), [1], "one group, without the episode playing");
            Ok(())
        });
        let _ = std::fs::remove_dir_all(&dir);
        r
    }
}
