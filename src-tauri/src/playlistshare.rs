//! Sharing playlists (since 3.5.0): a playlist is saved as a file that other people (or other podcast apps) can open, and such a file
//! becomes a playlist again.
//!
//! Two formats:
//! - Podcast list (.xml): the format of Podcasting 2.0 for lists of episodes - an RSS channel with <podcast:medium>podcastL</podcast:medium>
//!   and one <podcast:remoteItem feedGuid=".." feedUrl=".." itemGuid=".."/> per episode. It names the episodes, not their files, so the
//!   reader gets them from the feeds of the podcasts (with chapters, transcripts, ...). This program also writes a title attribute (not
//!   part of the standard, ignored by other apps) to name episodes that cannot be found. Import reads only this format.
//! - M3U8 playlist (.m3u8): the addresses of the media files with title and length, for media players (VLC, foobar2000, ...). Export only.
//!
//! Import (see import): every podcast of the list is looked up by its feed address or podcast guid; podcasts not known yet are loaded
//! without subscribing them (like a preview in 'Discover'; the clean-up keeps them while their episodes are in a playlist, see
//! cleaner.rs) - at most 50 per list, one after the other. The episodes are then found by their guid; missing ones are counted.

use crate::core::Core;
use crate::db::{one, rows};
use crate::feedparse::ListItem;
use crate::util::xml_escape as esc;
use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// At most this many podcasts of a list are loaded from the web during an import
const MAX_NEW_FEEDS: usize = 50;

/// Text of a field of a row
fn s<'a>(r: &'a Value, k: &str) -> &'a str {
    r[k].as_str().unwrap_or("")
}

/// The episodes of a playlist (for a smart playlist the episodes its rules find now) with what the files need
fn episodes(c: &Connection, pid: i64) -> Result<(String, Vec<Value>)> {
    let name: String = one(c, "SELECT name FROM playlists WHERE id=?", [pid])?.unwrap_or_default();
    let ids = crate::commands::playlist_ids(c, pid)?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(r) = rows(
            c,
            "SELECT e.guid, e.title, e.duration, CASE WHEN e.media_url<>'' THEN e.media_url ELSE e.audio_url END AS url, s.feed_url, s.pod_guid, s.title AS show
             FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.id=?",
            [id],
        )?
        .pop()
        {
            out.push(r);
        }
    }
    Ok((name, out))
}

/// The podcast list (RSS, see the module comment) of a playlist
pub fn podlist_text(name: &str, eps: &[Value], version: &str) -> String {
    let items: Vec<String> = eps
        .iter()
        .map(|e| {
            let guid = if s(e, "pod_guid").is_empty() { String::new() } else { format!(" feedGuid=\"{}\"", esc(s(e, "pod_guid"))) };
            format!(
                "    <podcast:remoteItem{guid} feedUrl=\"{}\" itemGuid=\"{}\" title=\"{}\"/>",
                esc(s(e, "feed_url")),
                esc(s(e, "guid")),
                esc(&format!("{} – {}", s(e, "show"), s(e, "title")))
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rss version=\"2.0\" xmlns:podcast=\"https://podcastindex.org/namespace/1.0\">\n  <channel>\n    <title>{}</title>\n    \
         <description>A playlist of podcast episodes</description>\n    <generator>AUTEVICO Mediaverse Podcasts {}</generator>\n    \
         <podcast:medium>podcastL</podcast:medium>\n{}\n  </channel>\n</rss>\n",
        esc(name),
        esc(version),
        items.join("\n")
    )
}

/// The M3U8 playlist of a playlist (the addresses of the files; lengths in seconds, -1 = unknown)
pub fn m3u_text(name: &str, eps: &[Value]) -> String {
    let one_line = |t: &str| t.replace(['\r', '\n'], " ");
    let mut out = format!("#EXTM3U\n#PLAYLIST:{}\n", one_line(name));
    for e in eps {
        let d = e["duration"].as_i64().filter(|d| *d > 0).unwrap_or(-1);
        out.push_str(&format!("#EXTINF:{d},{} - {}\n{}\n", one_line(s(e, "show")), one_line(s(e, "title")), s(e, "url")));
    }
    out
}

/// File name of a playlist name (without characters that systems do not allow in names)
fn file_name(name: &str, ext: &str) -> String {
    let base: String = name.chars().map(|ch| if "\\/:*?\"<>|".contains(ch) || ch.is_control() { '_' } else { ch }).collect();
    let base = base.trim().trim_matches('.');
    format!("{}.{ext}", if base.is_empty() { "Playlist" } else { base })
}

/// Saves a playlist to a file the user chooses: format 'podlist' or 'm3u'. Returns the number of episodes, null if cancelled, 0 if the
/// playlist is empty.
pub async fn export(core: &Arc<Core>, pid: i64, format: &str) -> Result<Value> {
    let (name, eps) = core.db.read(move |c| episodes(c, pid)).await?;
    if eps.is_empty() {
        return Ok(json!(0));
    }
    let (data, fname, filter): (String, String, (&str, &[&str])) = if format == "m3u" {
        (m3u_text(&name, &eps), file_name(&name, "m3u8"), ("M3U", &["m3u8", "m3u"]))
    } else {
        (podlist_text(&name, &eps, &core.version), file_name(&name, "xml"), ("Podcast list", &["xml"]))
    };
    match crate::platform::save_bytes(core, "", None, &fname, filter, data.into_bytes(), None).await? {
        Some(_) => Ok(json!(eps.len())),
        None => Ok(Value::Null),
    }
}

/// Opens a podcast list chosen by the user and makes a playlist of it (see import_text). Returns null if cancelled.
pub async fn import(core: &Arc<Core>) -> Result<Value> {
    let Some(p) = crate::platform::pick_file(core, ("Podcast list", &["xml", "rss"])).await else { return Ok(Value::Null) };
    let bytes = tokio::fs::read(&p).await?;
    if crate::platform::is_temp(core, &p) {
        let _ = tokio::fs::remove_file(&p).await;
    }
    anyhow::ensure!(bytes.len() < 5_000_000, "File too large");
    import_text(core, &String::from_utf8_lossy(&bytes)).await
}

/// Makes a playlist of the text of a podcast list: { id, name, n (episodes found), missing (the titles of those not found, at most 20),
/// nMissing }. The playlist gets the title of the list (or 'Playlist'); an empty result creates no playlist (id 0).
pub async fn import_text(core: &Arc<Core>, xml: &str) -> Result<Value> {
    let (title, items) = crate::feedparse::read_podlist(xml)?;
    // The podcasts of the list: known ones by address or guid, unknown ones are loaded (without subscribing)
    let mut show_of: HashMap<(String, String), Option<i64>> = HashMap::new();
    let mut loaded = 0;
    for it in &items {
        let key = (it.feed_url.clone(), it.feed_guid.clone());
        if show_of.contains_key(&key) {
            continue;
        }
        let (u, g) = key.clone();
        let mut id = core.db.read(move |c| find_show(c, &u, &g)).await?;
        if id.is_none() && !it.feed_url.is_empty() && loaded < MAX_NEW_FEEDS {
            loaded += 1;
            if let Ok(r) = crate::feeds::load_feed(core, &it.feed_url, false).await {
                id = r["showId"].as_i64();
            }
        }
        show_of.insert(key, id);
    }
    // The episodes
    let found: Vec<(Option<i64>, &ListItem)> = {
        let pairs: Vec<(Option<i64>, ListItem)> = items.iter().map(|it| (show_of[&(it.feed_url.clone(), it.feed_guid.clone())], it.clone())).collect();
        let ids = core
            .db
            .read(move |c| {
                pairs
                    .iter()
                    .map(|(sid, it)| match sid {
                        Some(sid) => one::<i64, _>(c, "SELECT id FROM episodes WHERE show_id=? AND guid=?", params![sid, it.item_guid]),
                        None => Ok(None),
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .await?;
        ids.into_iter().zip(items.iter()).collect()
    };
    let mut ids: Vec<i64> = Vec::new();
    for (id, _) in &found {
        if let Some(id) = id
            && !ids.contains(id)
        {
            ids.push(*id);
        }
    }
    let missing: Vec<String> = found.iter().filter(|(id, _)| id.is_none()).map(|(_, it)| if it.title.is_empty() { it.item_guid.clone() } else { it.title.clone() }).collect();
    let name = if title.is_empty() { "Playlist".to_string() } else { title };
    let pid = if ids.is_empty() {
        0
    } else {
        let (n2, ids2) = (name.clone(), ids.clone());
        let pid = core.db.write(move |c| crate::commands::create_playlist(c, &n2, &ids2)).await?;
        core.data_changed("playlists");
        pid
    };
    Ok(json!({ "id": pid, "name": name, "n": ids.len(), "nMissing": missing.len(), "missing": missing.iter().take(20).collect::<Vec<_>>() }))
}

/// A known podcast (subscribed or not) by feed address (compared normalised) or podcast guid
fn find_show(c: &Connection, url: &str, guid: &str) -> Result<Option<i64>> {
    if !url.is_empty() {
        let norm = crate::feeds::norm_url(url);
        for r in rows(c, "SELECT id, feed_url FROM shows ORDER BY subscribed DESC, id", [])? {
            if crate::feeds::norm_url(s(&r, "feed_url")) == norm {
                return Ok(r["id"].as_i64());
            }
        }
    }
    if !guid.is_empty() {
        return one(c, "SELECT id FROM shows WHERE lower(pod_guid)=? ORDER BY subscribed DESC, id LIMIT 1", [guid]);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A podcast list written by podlist_text is read back by read_podlist (also with another prefix of the namespace); M3U8 lines
    #[test]
    fn podcast_list_round_trip() {
        let eps = vec![
            json!({ "guid": "g-1", "title": "First & best", "duration": 61, "url": "https://example.org/1.mp3", "feed_url": "https://example.org/feed",
                    "pod_guid": "917393e3-1b1e-5cef-ace4-edaa54e1f810", "show": "Show & Co" }),
            json!({ "guid": "g-2", "title": "Second\nline", "duration": 0, "url": "https://example.org/2.mp3", "feed_url": "https://example.org/other",
                    "pod_guid": "", "show": "Other" }),
        ];
        let x = podlist_text("My list", &eps, "3.5.0");
        let (title, items) = crate::feedparse::read_podlist(&x).expect("list");
        assert_eq!(title, "My list");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].feed_guid, "917393e3-1b1e-5cef-ace4-edaa54e1f810");
        assert_eq!((items[0].item_guid.as_str(), items[0].title.as_str()), ("g-1", "Show & Co – First & best"));
        assert_eq!((items[1].feed_url.as_str(), items[1].feed_guid.as_str()), ("https://example.org/other", ""));
        let other = x.replace("xmlns:podcast=", "xmlns:pi=").replace("podcast:", "pi:");
        assert_eq!(crate::feedparse::read_podlist(&other).expect("other prefix").1, items);
        // (not a podcast list: an ordinary feed)
        assert!(crate::feedparse::read_podlist("<rss><channel><title>Feed</title></channel></rss>").is_err());
        let m = m3u_text("My list", &eps);
        assert_eq!(m, "#EXTM3U\n#PLAYLIST:My list\n#EXTINF:61,Show & Co - First & best\nhttps://example.org/1.mp3\n#EXTINF:-1,Other - Second line\nhttps://example.org/2.mp3\n");
        assert_eq!(file_name(" a/b: c? ", "xml"), "a_b_ c_.xml");
        assert_eq!(file_name("..", "m3u8"), "Playlist.m3u8");
    }
}
