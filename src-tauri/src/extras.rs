//! Chapters and transcripts of episodes (Podcasting 2.0 / Podlove / ID3), loaded when needed and read into a uniform form. The results
//! are kept in the table ext_cache so that every file is loaded only once.
//!
//! Chapters [{ start, title, url, img }] (start in seconds, sorted), from the first source that has some:
//!   1. <psc:chapters> inside the feed (Podlove Simple Chapters, column chapters_inline)
//!   2. the chapter file of <podcast:chapters> (JSON: { chapters: [{ startTime, title, url, img, toc }] }; entries with toc = false are
//!      only meant for the display of pictures and are left out)
//!   3. the chapter marks (CHAP frames) of the ID3 tag at the start of an MP3 file - many podcast tools (Podlove, Auphonic, Hindenburg, ...)
//!      write them; read from the downloaded file or the first bytes of the file on the server
//!   4. (since 3.5.3) the chapter list of an MP4 file on this device (M4B audio books, downloads; see local.rs)
//!   5. (since 3.5.3) none of these: a table of contents made from the timed transcript (toc.rs), its entries marked { gen: true }
//!
//! Transcript { timed, repaired, lang, segments: [{ start, end, speaker, text }] } (start/end in seconds; timed = false: only text
//! without times), from the transcript files of <podcast:transcript>, by preference JSON, WebVTT, SRT, HTML, plain text. Reading the files
//! - including the correction of their errors - is done by transcript.rs.

use crate::core::{Core, lock, now_ms};
use crate::db::{exec, row};
use crate::feeds::is_web;
use anyhow::{Result, anyhow, bail};
use futures_util::StreamExt;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

/// Larger chapter/transcript files are not loaded
const MAX_FILE: usize = 15 * 1024 * 1024;
/// Only ID3 tags up to this size are read (they may contain large pictures)
const MAX_ID3: usize = 4 * 1024 * 1024;
/// Entries of the cache are used for this many days
const CACHE_DAYS: i64 = 30;
const DAY: i64 = 86_400_000;

/// State: one lock per file being loaded, so that concurrent requests for the same file wait for the same download
#[derive(Default)]
pub struct Extras {
    inflight: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

/* ---------- Cache ---------- */

async fn cache_get(core: &Arc<Core>, key: &str) -> Option<Value> {
    let k = key.to_string();
    let r = core.db.read(move |c| row(c, "SELECT data, fetched_at FROM ext_cache WHERE url=?", [k])).await.ok()??;
    if now_ms() - crate::db::i(&r, "fetched_at") > CACHE_DAYS * DAY {
        return None;
    }
    serde_json::from_str(crate::db::s(&r, "data")).ok()
}

async fn cache_set(core: &Arc<Core>, key: &str, v: &Value) {
    let (k, d) = (key.to_string(), v.to_string());
    let _ = core.db.write(move |c| exec(c, "INSERT OR REPLACE INTO ext_cache(url, data, fetched_at) VALUES(?,?,?)", rusqlite::params![k, d, now_ms()])).await;
}

/// Value of `key` from the cache, or loaded with `load` (and then cached). A load error is passed on and not cached.
pub(crate) async fn cached<F, Fut>(core: &Arc<Core>, key: &str, load: F) -> Result<Value>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Value>>,
{
    if let Some(v) = cache_get(core, key).await {
        return Ok(v);
    }
    let m = lock(&core.extras.inflight).entry(key.to_string()).or_default().clone();
    let _g = m.lock().await;
    // (a concurrent request may have loaded it while this one waited)
    if let Some(v) = cache_get(core, key).await {
        return Ok(v);
    }
    let r = load().await;
    lock(&core.extras.inflight).remove(key);
    let v = r?;
    cache_set(core, key, &v).await;
    Ok(v)
}

/// Text of a web address (at most MAX_FILE; a byte order mark at the start is removed)
async fn get_text(core: &Arc<Core>, url: &str) -> Result<String> {
    let (buf, _) = get_bytes(core, url).await?;
    let s = String::from_utf8_lossy(&buf).into_owned();
    Ok(s.strip_prefix('\u{feff}').map(String::from).unwrap_or(s))
}

/// Content of a web address (at most MAX_FILE) and the charset the server names in its Content-Type, if any
async fn get_bytes(core: &Arc<Core>, url: &str) -> Result<(Vec<u8>, Option<String>)> {
    let res = core.http.get(url).send().await?;
    if !res.status().is_success() {
        bail!("HTTP {}", res.status().as_u16());
    }
    if res.content_length().unwrap_or(0) as usize > MAX_FILE {
        bail!("File too large");
    }
    let charset = res
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|ct| ct.split(';').find_map(|p| p.trim().strip_prefix("charset=").map(|c| c.trim_matches('"').to_string())));
    let mut buf = Vec::new();
    let mut st = res.bytes_stream();
    while let Some(ch) = st.next().await {
        buf.extend_from_slice(&ch?);
        if buf.len() > MAX_FILE {
            bail!("File too large");
        }
    }
    Ok((buf, charset))
}

/// The first `need` bytes of a file on the server (Range request; if the server ignores it, the download is stopped after `need` bytes)
async fn get_head(core: &Arc<Core>, url: &str, need: usize) -> Result<Vec<u8>> {
    let res = core.http.get(url).header("Range", format!("bytes=0-{}", need - 1)).send().await?;
    if !res.status().is_success() {
        bail!("HTTP {}", res.status().as_u16());
    }
    let mut buf = Vec::with_capacity(need);
    let mut st = res.bytes_stream();
    while buf.len() < need {
        match st.next().await {
            Some(ch) => buf.extend_from_slice(&ch?),
            None => break,
        }
    }
    buf.truncate(need);
    Ok(buf)
}

/* ---------- Chapters ---------- */

/// A web address or null
fn web_or_null(v: &Value) -> Value {
    match v.as_str() {
        Some(u) if is_web(u) => json!(u),
        _ => Value::Null,
    }
}

/// Validates and sorts chapters: only valid start times, title at most 300 characters, links only as web addresses, at most 500 chapters
fn fix_chapters(list: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = list
        .into_iter()
        .filter_map(|c| {
            let start = c["start"].as_f64().filter(|s| s.is_finite() && *s >= 0.0)?;
            let title: String = c["title"].as_str().unwrap_or("").chars().take(300).collect();
            Some(json!({ "start": start, "title": title, "url": web_or_null(&c["url"]), "img": web_or_null(&c["img"]) }))
        })
        .collect();
    out.sort_by(|a, b| a["start"].as_f64().partial_cmp(&b["start"].as_f64()).unwrap_or(std::cmp::Ordering::Equal));
    out.truncate(500);
    out
}

/// Chapter file of <podcast:chapters> (JSON)
fn read_chapter_json(text: &str) -> Result<Vec<Value>> {
    let j: Value = serde_json::from_str(text)?;
    let list = j["chapters"].as_array().cloned().unwrap_or_default();
    Ok(fix_chapters(
        list.into_iter()
            .filter(|c| c.is_object() && c["toc"] != json!(false))
            .map(|c| {
                let start = c["startTime"].as_f64().or_else(|| c["startTime"].as_str().and_then(|s| s.trim().parse().ok()));
                json!({ "start": start, "title": c["title"], "url": c["url"], "img": c["img"] })
            })
            .collect(),
    ))
}

/// Size of an ID3 tag from the 4 'syncsafe' bytes (7 bits each)
fn syncsafe(b: &[u8], o: usize) -> usize {
    ((b[o] as usize & 0x7f) << 21) | ((b[o + 1] as usize & 0x7f) << 14) | ((b[o + 2] as usize & 0x7f) << 7) | (b[o + 3] as usize & 0x7f)
}

/// Decodes UTF-16 bytes (big or little endian)
fn utf16(b: &[u8], be: bool) -> String {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|p| if be { u16::from_be_bytes([p[0], p[1]]) } else { u16::from_le_bytes([p[0], p[1]]) }).collect();
    String::from_utf16_lossy(&units)
}

/// Text of an ID3 text frame (first byte = encoding: 0 Latin-1, 1 UTF-16 with BOM, 2 UTF-16BE, 3 UTF-8); only the first value
fn id3_text(b: &[u8]) -> String {
    if b.is_empty() {
        return String::new();
    }
    let body = &b[1..];
    let s = match b[0] {
        1 => {
            if body.starts_with(&[0xfe, 0xff]) {
                utf16(&body[2..], true)
            } else if body.starts_with(&[0xff, 0xfe]) {
                utf16(&body[2..], false)
            } else {
                utf16(body, false)
            }
        }
        2 => utf16(body, true),
        3 => String::from_utf8_lossy(body).into_owned(),
        _ => body.iter().map(|&c| c as char).collect(),
    };
    s.trim_start_matches('\u{feff}').split('\0').next().unwrap_or("").trim().to_string()
}

/// The frames of a region of an ID3 tag: (id, data)
fn id3_frames(buf: &[u8], mut from: usize, to: usize, ver: u8) -> Vec<(String, &[u8])> {
    let mut out = vec![];
    while from + 10 <= to {
        let id = &buf[from..from + 4];
        if !id.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
            break;
        }
        let size = if ver == 4 { syncsafe(buf, from + 4) } else { u32::from_be_bytes([buf[from + 4], buf[from + 5], buf[from + 6], buf[from + 7]]) as usize };
        if size == 0 || from + 10 + size > to {
            break;
        }
        out.push((String::from_utf8_lossy(id).into_owned(), &buf[from + 10..from + 10 + size]));
        from += 10 + size;
    }
    out
}

/// Chapter marks of an ID3v2 tag: CHAP frames with their title (TIT2) and link (WXXX)
pub fn read_id3_chapters(buf: &[u8]) -> Vec<Value> {
    if buf.len() < 10 || &buf[0..3] != b"ID3" {
        return vec![];
    }
    let (ver, flags) = (buf[3], buf[5]);
    let end = buf.len().min(10 + syncsafe(buf, 6));
    let mut pos = 10;
    if flags & 0x40 != 0 && buf.len() >= 14 {
        // extended header
        pos += if ver == 4 { syncsafe(buf, 10) } else { u32::from_be_bytes([buf[10], buf[11], buf[12], buf[13]]) as usize + 4 };
    }
    let mut chapters = vec![];
    for (id, data) in id3_frames(buf, pos, end, ver) {
        if id != "CHAP" {
            continue;
        }
        let Some(z) = data.iter().position(|&b| b == 0) else { continue };
        if z + 17 > data.len() {
            continue;
        }
        let start = u32::from_be_bytes([data[z + 1], data[z + 2], data[z + 3], data[z + 4]]) as f64 / 1000.0;
        let (mut title, mut url) = (String::new(), Value::Null);
        // the sub frames lie behind element id and 16 bytes of times/offsets
        for (sid, sd) in id3_frames(data, z + 17, data.len(), ver) {
            if sid == "TIT2" {
                title = id3_text(sd);
            } else if sid == "WXXX" && !sd.is_empty() {
                // encoding, description (terminated by one or - in UTF-16 - two zero bytes), then the address in Latin-1
                let wide = sd[0] == 1 || sd[0] == 2;
                let z2 = if wide {
                    (1..sd.len().saturating_sub(1)).step_by(2).find(|&k| sd[k] == 0 && sd[k + 1] == 0).map(|k| k + 2)
                } else {
                    sd[1..].iter().position(|&b| b == 0).map(|k| k + 2)
                };
                if let Some(z2) = z2.filter(|z2| *z2 <= sd.len()) {
                    let u: String = sd[z2..].iter().map(|&c| c as char).collect::<String>().trim_end_matches('\0').trim().to_string();
                    if is_web(&u) {
                        url = json!(u);
                    }
                }
            }
        }
        chapters.push(json!({ "start": start, "title": title, "url": url, "img": null }));
    }
    fix_chapters(chapters)
}

/// Chapters from the ID3 tag of an episode (from the downloaded file if there is one, otherwise from the start of the file on the server)
async fn id3_chapters(core: &Arc<Core>, e: &Value) -> Result<Vec<Value>> {
    let path = crate::db::s(e, "dl_path").to_string();
    let head = if crate::db::s(e, "dl_state") == "done" && !path.is_empty() && std::path::Path::new(&path).is_file() {
        tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
            use std::io::Read;
            let mut f = std::fs::File::open(&path)?;
            let mut h = [0u8; 10];
            if f.read_exact(&mut h).is_err() || &h[0..3] != b"ID3" {
                return Ok(vec![]);
            }
            let size = MAX_ID3.min(10 + syncsafe(&h, 6));
            let mut buf = h.to_vec();
            buf.resize(size, 0);
            let n = f.read(&mut buf[10..])?;
            buf.truncate(10 + n);
            Ok(buf)
        })
        .await??
    } else {
        let url = crate::db::s(e, "audio_url");
        if !is_web(url) {
            return Ok(vec![]);
        }
        let h = get_head(core, url, 10).await?;
        if h.len() < 10 || &h[0..3] != b"ID3" {
            return Ok(vec![]);
        }
        let size = 10 + syncsafe(&h, 6);
        if size > MAX_ID3 {
            return Ok(vec![]);
        }
        get_head(core, url, size).await?
    };
    Ok(read_id3_chapters(&head))
}

/// true if the episode is an MP3 file (only those can have ID3 chapter marks)
pub fn is_mp3(mime: &str, url: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.mp3(\?|$)").unwrap());
    let m = mime.to_lowercase();
    m.contains("mpeg") || m.contains("mp3") || RE.is_match(url)
}

/// The chapters of an episode (see the top of this file); [] if there are none
pub async fn chapters(core: &Arc<Core>, id: i64) -> Vec<Value> {
    let Ok(Some(e)) = core
        .db
        .read(move |c| row(c, "SELECT id, audio_url, mime, dl_state, dl_path, chapters_url, chapters_inline, is_video, my_chapters FROM episodes WHERE id=?", [id]))
        .await
    else {
        return vec![];
    };
    // Own chapters of the user come first (since 3.5.5, see mychapters.rs; marked 'own')
    let own = crate::mychapters::as_chapters(crate::db::s(&e, "my_chapters"));
    if !own.is_empty() {
        return own;
    }
    let inline = crate::db::s(&e, "chapters_inline");
    if !inline.is_empty()
        && let Ok(list) = serde_json::from_str::<Vec<Value>>(inline)
    {
        let c = fix_chapters(list);
        if !c.is_empty() {
            return c;
        }
    }
    let curl = crate::db::s(&e, "chapters_url").to_string();
    if !curl.is_empty()
        && let Ok(v) = cached(core, &curl, || async { Ok(json!(read_chapter_json(&get_text(core, &curl).await?)?)) }).await
        && v.as_array().is_some_and(|a| !a.is_empty())
    {
        return v.as_array().cloned().unwrap_or_default();
    }
    // MP4 files on this device (audio books, downloads): their chapter list (see local.rs)
    let path = crate::db::s(&e, "dl_path").to_string();
    if crate::db::s(&e, "dl_state") == "done" && crate::local::is_mp4_file(&path) {
        let list = tokio::task::spawn_blocking(move || crate::local::mp4_chapters(std::path::Path::new(&path))).await.unwrap_or_default();
        let c = fix_chapters(list.into_iter().map(|(start, title)| json!({ "start": start, "title": title, "url": null, "img": null })).collect());
        if !c.is_empty() {
            return c;
        }
    }
    if is_mp3(crate::db::s(&e, "mime"), crate::db::s(&e, "audio_url")) && crate::db::i(&e, "is_video") == 0 {
        let key = format!("id3:{}", crate::db::s(&e, "audio_url"));
        if let Ok(v) = cached(core, &key, || async { Ok(json!(id3_chapters(core, &e).await?)) }).await
            && v.as_array().is_some_and(|a| !a.is_empty())
        {
            return v.as_array().cloned().unwrap_or_default();
        }
    }
    // No chapters: a table of contents made from the timed transcript (see toc.rs, since 3.5.3; setting 'autoToc'), marked 'gen'
    if core.set().b("autoToc") {
        let tr = transcript(core, id).await;
        if tr["timed"].as_bool() == Some(true) {
            let segs: Vec<(f64, String)> = tr["segments"]
                .as_array()
                .map(|a| a.iter().map(|s| (s["start"].as_f64().unwrap_or(0.0), s["text"].as_str().unwrap_or("").to_string())).collect())
                .unwrap_or_default();
            let toc = tokio::task::spawn_blocking(move || crate::toc::build(&segs)).await.unwrap_or_default();
            return toc.into_iter().map(|(start, title)| json!({ "start": start, "title": title, "url": null, "img": null, "gen": true })).collect();
        }
    }
    vec![]
}

/* ---------- Transcripts ---------- */

/// Version of the transcript reader (transcript.rs): part of the cache key, so that transcripts read by an older version - perhaps
/// wrongly - are read again
const TR_VERSION: u32 = 2;

/// Rank of a transcript format (lower = preferred): JSON, WebVTT, SRT, HTML, plain text; 99 = unknown
fn rank(t: &Value) -> usize {
    let ty = t["type"].as_str().filter(|s| !s.is_empty()).or(t["url"].as_str()).unwrap_or("").to_lowercase();
    let pref: [&[&str]; 5] = [&["json"], &["vtt"], &["srt", "subrip"], &["html"], &["plain", "text"]];
    pref.iter().position(|ws| ws.iter().any(|w| ty.contains(w))).unwrap_or(99)
}

/// The transcript of an episode (see the top of this file) as sent to the UI, or null. The files are tried in the order of their
/// format; the first one with times wins, otherwise the first readable one (a file without times is only used if no other file has
/// times). Read transcripts also go into the search index (see trindex.rs).
pub async fn transcript(core: &Arc<Core>, id: i64) -> Value {
    let v = load_transcript(core, id, true).await;
    if !v.is_null() {
        crate::trindex::store(core, id, &v).await;
    }
    v
}

/// Loads and reads the transcript of an episode (see transcript). `use_cache` = keep the result in ext_cache (not for the loading in the
/// background for the search index, which would otherwise fill the cache with transcripts nobody opens)
pub async fn load_transcript(core: &Arc<Core>, id: i64, use_cache: bool) -> Value {
    let Ok(Some(tr)) = core.db.read(move |c| crate::db::one::<String, _>(c, "SELECT COALESCE(transcripts, '') FROM episodes WHERE id=?", [id])).await else {
        return Value::Null;
    };
    let mut list: Vec<Value> = serde_json::from_str::<Vec<Value>>(&tr).unwrap_or_default().into_iter().filter(|t| is_web(t["url"].as_str().unwrap_or(""))).collect();
    list.sort_by_key(rank);
    let mut untimed: Option<Value> = None;
    for t in list {
        let url = t["url"].as_str().unwrap_or("").to_string();
        let load = || async {
            let (bytes, charset) = get_bytes(core, &url).await?;
            let (text, enc_fixed) = crate::transcript::decode(&bytes, charset.as_deref());
            let mut tr = crate::transcript::read(&text, rank(&t)).ok_or_else(|| anyhow!("empty"))?;
            tr.repaired |= enc_fixed;
            Ok(tr.to_json(t["lang"].as_str().unwrap_or("")))
        };
        let key = format!("tr{TR_VERSION}:{url}");
        let r = if use_cache {
            cached(core, &key, load).await
        } else {
            match cache_get(core, &key).await {
                Some(v) => Ok(v),
                None => load().await,
            }
        };
        if let Ok(v) = r {
            if v["timed"].as_bool() == Some(true) {
                return v;
            }
            untimed.get_or_insert(v);
        }
    }
    // (no transcript with times in the feed: one made on this device, see whisper.rs)
    match untimed {
        Some(v) => v,
        None => crate::whisper::local(core, id).await,
    }
}

/// The transcript of an episode only if it is already on this device: a file of the feed read before (in the cache) or one made with
/// Whisper - nothing is loaded from the internet (for the export of notes, see notesexport.rs). Null if there is none.
pub async fn cached_transcript(core: &Arc<Core>, id: i64) -> Value {
    let Ok(Some(tr)) = core.db.read(move |c| crate::db::one::<String, _>(c, "SELECT COALESCE(transcripts, '') FROM episodes WHERE id=?", [id])).await else {
        return Value::Null;
    };
    let mut list: Vec<Value> = serde_json::from_str::<Vec<Value>>(&tr).unwrap_or_default();
    list.sort_by_key(rank);
    let mut untimed = Value::Null;
    for t in list {
        if let Some(v) = cache_get(core, &format!("tr{TR_VERSION}:{}", t["url"].as_str().unwrap_or(""))).await {
            if v["timed"].as_bool() == Some(true) {
                return v;
            }
            if untimed.is_null() {
                untimed = v;
            }
        }
    }
    if untimed.is_null() { crate::whisper::local(core, id).await } else { untimed }
}

/// Removes old entries of the cache (at startup)
pub async fn cleanup(core: &Arc<Core>) {
    let _ = core.db.write(|c| exec(c, "DELETE FROM ext_cache WHERE fetched_at < ?", [now_ms() - CACHE_DAYS * DAY])).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id3() {
        // ID3v2.4 tag with one CHAP frame (element id 'ch0', start 5000 ms) containing TIT2 'Intro' (UTF-8)
        let tit2 = [b"TIT2".as_slice(), &[0, 0, 0, 7, 0, 0], &[3], b"Intro\0"].concat();
        let chap_body = [b"ch0\0".as_slice(), &5000u32.to_be_bytes(), &9000u32.to_be_bytes(), &[0xff; 8], &tit2].concat();
        let n = chap_body.len() as u8;
        let chap = [b"CHAP".as_slice(), &[0, 0, 0, n, 0, 0], &chap_body].concat();
        let m = chap.len() as u8;
        let tag = [b"ID3".as_slice(), &[4, 0, 0, 0, 0, 0, m], &chap].concat();
        let c = read_id3_chapters(&tag);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0]["start"], 5.0);
        assert_eq!(c[0]["title"], "Intro");
        assert!(is_mp3("audio/mpeg", ""));
        assert!(is_mp3("", "https://x/a.MP3?x=1"));
    }

    #[test]
    fn ranks() {
        assert_eq!(rank(&json!({"type": "application/json"})), 0);
        assert_eq!(rank(&json!({"type": "text/vtt"})), 1);
        assert_eq!(rank(&json!({"type": "application/x-subrip"})), 2);
        assert_eq!(rank(&json!({"type": "text/html"})), 3);
        assert_eq!(rank(&json!({"type": "text/plain"})), 4);
        assert_eq!(chapters_title_len(), 300);
    }

    fn chapters_title_len() -> usize {
        let c = fix_chapters(vec![json!({"start": 1.0, "title": "x".repeat(400), "url": "ftp://no"})]);
        assert_eq!(c[0]["url"], Value::Null);
        c[0]["title"].as_str().unwrap().len()
    }
}
