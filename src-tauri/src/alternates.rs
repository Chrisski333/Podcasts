//! Other versions of the media file of an episode (Podcasting 2.0 <podcast:alternateEnclosure>, since 3.4.2): many podcasts offer an
//! episode as a smaller file (e.g. Opus at 32 kbit/s for mobile data), in a higher quality, as video or in another language.
//!
//! The versions of an episode are read from the feed (feedparse::alternates) into episodes.alternates. Which file is played and downloaded
//! is decided here and kept in episodes.media_url ('' = the file of <enclosure>, episodes.audio_url):
//!   1. the version the user chose for this episode in its window (episodes.alt_choice), as long as the feed still offers it
//!   2. otherwise the setting 'altPref': 'feed' = always the file of <enclosure> (default), 'small' = the smallest file, 'best' = the file
//!      of the highest quality. Only versions of the same kind (audio for an audio episode, video for a video episode), of the language
//!      of the podcast (or without a language) and of a format this system can play take part; the file of <enclosure> always does.
//!
//! media_url is worked out anew after every update of a feed, after a change of 'altPref' and after a choice in the episode window (apply).
//! audio_url itself stays the file of the feed: it identifies the episode for the gpodder synchronisation and the chapter marks.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One version of the media file (stored as JSON in episodes.alternates; the short field names are those of the UI)
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Alternate {
    /// Address of the file (the first web address of its <podcast:source> elements)
    pub url: String,
    /// MIME type, e.g. 'audio/opus' ('' if not given)
    #[serde(rename = "type", default)]
    pub kind: String,
    /// Size in bytes (0 = unknown)
    #[serde(default)]
    pub len: i64,
    /// Bit rate in bits per second (0 = unknown)
    #[serde(default)]
    pub bitrate: i64,
    /// Height of a video in pixels (0 = audio or unknown)
    #[serde(default)]
    pub height: i64,
    /// Language code ('' = the language of the podcast)
    #[serde(default)]
    pub lang: String,
    /// Own name of the version given by the feed, e.g. 'Low bandwidth' ('' = none)
    #[serde(default)]
    pub title: String,
    /// Codecs, e.g. 'opus' ('' = not given)
    #[serde(default)]
    pub codecs: String,
}

/// The allowed values of the setting 'altPref'
pub const PREFS: [&str; 3] = ["feed", "small", "best"];

/// The current value of 'altPref' (kept here, so that the update of a feed - which has no access to the settings - can use it; set at
/// program start and with every change of the settings, see Core::set_settings)
static PREF: std::sync::RwLock<&'static str> = std::sync::RwLock::new("feed");

/// Sets the current value of 'altPref'; returns whether it changed
pub fn set_pref(v: &str) -> bool {
    let v = PREFS.iter().find(|p| **p == v).copied().unwrap_or("feed");
    let mut g = PREF.write().unwrap_or_else(|e| e.into_inner());
    std::mem::replace(&mut *g, v) != v
}

/// The current value of 'altPref'
pub fn pref() -> &'static str {
    *PREF.read().unwrap_or_else(|e| e.into_inner())
}

/// Can the web view of this system play the format? The web views of Apple (WebKit on macOS and iOS) cannot play Ogg, Opus and WebM
/// files in an <audio> element; the others (WebView2, WebKitGTK with GStreamer, Android WebView) can.
fn playable(kind: &str, url: &str, codecs: &str) -> bool {
    if !cfg!(any(target_os = "macos", target_os = "ios")) {
        return true;
    }
    let path = url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    let k = kind.to_ascii_lowercase();
    !(k.contains("ogg") || k.contains("opus") || k.contains("webm") || codecs.contains("opus") || codecs.contains("vorbis")
        || [".ogg", ".oga", ".opus", ".webm"].iter().any(|e| path.ends_with(e)))
}

/// Is the version a video? (MIME type 'video/...' or a height)
fn is_video(a: &Alternate) -> bool {
    a.kind.starts_with("video/") || a.height > 0
}

/// Bits per second of a file: the given bit rate, else size * 8 / duration (0 = unknown)
fn rate(bitrate: i64, len: i64, duration: i64) -> i64 {
    if bitrate > 0 {
        bitrate
    } else if len > 0 && duration > 0 {
        len * 8 / duration
    } else {
        0
    }
}

/// The episode as far as the choice of its file needs it
pub struct Ep<'a> {
    /// File of <enclosure> (episodes.audio_url) and its MIME type and size (0 = unknown)
    pub main: &'a str,
    pub main_len: i64,
    /// Duration in seconds (0 = unknown) and whether the episode is a video
    pub duration: i64,
    pub video: bool,
    /// Language of the podcast ('' = unknown)
    pub show_lang: &'a str,
    /// The versions from the feed and the user's choice ('' = automatic)
    pub alts: &'a [Alternate],
    pub choice: &'a str,
}

/// The file to play for an episode: '' = the file of <enclosure>, else the address of one of its versions (see the top of this file)
pub fn choose(pref: &str, e: &Ep) -> String {
    if !e.choice.is_empty() {
        if e.choice == e.main {
            return String::new();
        }
        if e.alts.iter().any(|a| a.url == e.choice) {
            return e.choice.to_string();
        }
    }
    if pref != "small" && pref != "best" {
        return String::new();
    }
    // (url, bits per second, size) of the candidates; the file of <enclosure> first, so that it wins a tie
    let mut cands: Vec<(&str, i64, i64)> = vec![(e.main, rate(0, e.main_len, e.duration), e.main_len)];
    for a in e.alts {
        let lang_ok = a.lang.is_empty() || e.show_lang.is_empty() || a.lang == e.show_lang;
        if is_video(a) == e.video && lang_ok && playable(&a.kind, &a.url, &a.codecs) {
            cands.push((&a.url, rate(a.bitrate, a.len, e.duration), a.len));
        }
    }
    // Only files with a known bit rate (or else a known size) can be compared
    let key = |c: &(&str, i64, i64)| if c.1 > 0 { c.1 } else { c.2 * 8 / e.duration.max(1) };
    let known: Vec<_> = cands.iter().filter(|c| key(c) > 0).collect();
    if known.len() < 2 {
        return String::new();
    }
    let best = if pref == "small" {
        known.iter().min_by_key(|c| key(c))
    } else {
        // (max_by_key returns the last of equal ones: reversed, so that the first - the file of <enclosure> - wins a tie)
        known.iter().rev().max_by_key(|c| key(c))
    };
    match best {
        Some(c) if c.0 != e.main => c.0.to_string(),
        _ => String::new(),
    }
}

/// The versions stored in episodes.alternates
pub fn parse(json: &str) -> Vec<Alternate> {
    serde_json::from_str(json).unwrap_or_default()
}

/// Works out episodes.media_url anew for the episodes matching `filter` (an SQL condition on e and s, e.g. "e.show_id = ?", with the
/// parameters `p`) - only those with versions or with a media_url set. Returns the number of changed episodes.
pub fn apply(c: &Connection, pref: &str, filter: &str, p: &[&dyn rusqlite::ToSql]) -> Result<usize> {
    let sql = format!(
        "SELECT e.id, e.audio_url, e.duration, e.is_video, e.alternates, e.alt_choice, e.media_url, s.language, e.enc_len
         FROM episodes e JOIN shows s ON s.id = e.show_id WHERE (e.alternates <> '[]' OR e.media_url <> '') AND ({filter})"
    );
    let mut changed = Vec::new();
    {
        let mut st = c.prepare(&sql)?;
        let mut rows = st.query(p)?;
        while let Some(r) = rows.next()? {
            let (id, main, dur, video): (i64, String, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
            let (alts, choice, cur, lang): (String, String, String, String) = (r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?);
            let alts = parse(&alts);
            let main_len: i64 = r.get(8)?;
            let ep = Ep { main: &main, main_len, duration: dur, video: video != 0, show_lang: &lang, alts: &alts, choice: &choice };
            let url = choose(pref, &ep);
            if url != cur {
                changed.push((id, url));
            }
        }
    }
    let mut up = c.prepare_cached("UPDATE episodes SET media_url=? WHERE id=?")?;
    for (id, url) in &changed {
        up.execute(params![url, id])?;
    }
    Ok(changed.len())
}

/// The versions of an episode for its window: the file of <enclosure> first (main = true), then the versions of the feed, each with
/// whether it is the one played now (current) and whether it can be played on this system (playable)
pub fn list(c: &Connection, id: i64) -> Result<Value> {
    let Some(r) = crate::db::row(c, "SELECT audio_url, mime, alternates, alt_choice, media_url, is_video FROM episodes WHERE id=?", [id])? else {
        return Ok(Value::Null);
    };
    let (main, cur) = (crate::db::s(&r, "audio_url").to_string(), crate::db::s(&r, "media_url").to_string());
    let mut out = vec![serde_json::json!({
        "url": main, "type": crate::db::s(&r, "mime"), "main": true, "current": cur.is_empty(), "playable": true,
        "video": crate::db::i(&r, "is_video") != 0,
    })];
    for a in parse(crate::db::s(&r, "alternates")) {
        let mut v = serde_json::to_value(&a)?;
        v["current"] = Value::Bool(a.url == cur);
        v["playable"] = Value::Bool(playable(&a.kind, &a.url, &a.codecs));
        v["video"] = Value::Bool(is_video(&a));
        out.push(v);
    }
    Ok(serde_json::json!({ "choice": crate::db::s(&r, "alt_choice"), "versions": out }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alt(url: &str, kind: &str, bitrate: i64, lang: &str) -> Alternate {
        Alternate { url: url.into(), kind: kind.into(), bitrate, lang: lang.into(), ..Default::default() }
    }

    #[test]
    fn choice_of_the_file() {
        let alts = vec![
            alt("https://x/small.mp3", "audio/mpeg", 32_000, ""),
            alt("https://x/hq.m4a", "audio/mp4", 256_000, ""),
            alt("https://x/fr.mp3", "audio/mpeg", 16_000, "fr"),
            alt("https://x/v.mp4", "video/mp4", 2_000_000, ""),
        ];
        // main file: 3600 s, 57.6 MB = 128 kbit/s
        let mut e = Ep { main: "https://x/a.mp3", main_len: 57_600_000, duration: 3600, video: false, show_lang: "de", alts: &alts, choice: "" };
        assert_eq!(choose("feed", &e), "");
        assert_eq!(choose("small", &e), "https://x/small.mp3", "the French version and the video do not take part");
        assert_eq!(choose("best", &e), "https://x/hq.m4a");
        // the user's choice wins over the setting, also a version that would not take part automatically
        e.choice = "https://x/fr.mp3";
        assert_eq!(choose("best", &e), "https://x/fr.mp3");
        e.choice = "https://x/a.mp3";
        assert_eq!(choose("small", &e), "", "the file of <enclosure> chosen");
        e.choice = "https://x/gone.mp3";
        assert_eq!(choose("small", &e), "https://x/small.mp3", "a choice no longer in the feed is ignored");
        // without a known size of the main file it still competes by nothing: only the versions with a known rate are compared
        e.choice = "";
        e.main_len = 0;
        assert_eq!(choose("small", &e), "https://x/small.mp3");
        // a single comparable file: no change
        let one = vec![alt("https://x/u.mp3", "audio/mpeg", 0, "")];
        let e2 = Ep { main: "https://x/a.mp3", main_len: 0, duration: 0, video: false, show_lang: "", alts: &one, choice: "" };
        assert_eq!(choose("small", &e2), "");
    }

    #[test]
    fn apply_to_the_database() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("podcasts-alt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let d = crate::db::Db::open(&dir.join("t.db"))?;
        d.w(test_body)
    }

    fn test_body(c: &Connection) -> Result<()> {
        c.execute_batch("INSERT INTO shows(id, feed_url, title, language) VALUES(1, 'https://x/f', 'S', 'en')")?;
        let alts = serde_json::to_string(&vec![alt("https://x/s.opus", "audio/mpeg", 24_000, "")])?;
        c.execute(
            "INSERT INTO episodes(id, show_id, guid, title, audio_url, duration, alternates) VALUES(5, 1, 'g', 't', 'https://x/a.mp3', 100, ?)",
            [&alts],
        )?;
        // (the main file has no known size, so only one file is comparable: no change; with its size the smaller version wins)
        assert_eq!(apply(c, "small", "e.show_id = ?", &[&1])?, 0);
        c.execute("UPDATE episodes SET enc_len=1600000 WHERE id=5", [])?;
        assert_eq!(apply(c, "small", "e.show_id = ?", &[&1])?, 1);
        assert_eq!(apply(c, "best", "1", &[])?, 1, "back to the main file (128 kbit/s)");
        c.execute("UPDATE episodes SET alt_choice='https://x/s.opus' WHERE id=5", [])?;
        assert_eq!(apply(c, "feed", "1", &[])?, 1);
        assert_eq!(crate::db::one::<String, _>(c, "SELECT media_url FROM episodes WHERE id=5", [])?.unwrap(), "https://x/s.opus");
        let l = list(c, 5)?;
        assert_eq!(l["versions"].as_array().unwrap().len(), 2);
        assert_eq!(l["versions"][1]["current"], true);
        assert_eq!(l["versions"][0]["main"], true);
        Ok(())
    }
}
