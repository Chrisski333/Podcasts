//! Chapters and transcripts of episodes (Podcasting 2.0 / Podlove / ID3), loaded when needed and read into a uniform form. The results
//! are kept in the table ext_cache so that every file is loaded only once.
//!
//! Chapters [{ start, title, url, img }] (start in seconds, sorted), from the first source that has some:
//!   1. <psc:chapters> inside the feed (Podlove Simple Chapters, column chapters_inline)
//!   2. the chapter file of <podcast:chapters> (JSON: { chapters: [{ startTime, title, url, img, toc }] }; entries with toc = false are
//!      only meant for the display of pictures and are left out)
//!   3. the chapter marks (CHAP frames) of the ID3 tag at the start of an MP3 file - many podcast tools (Podlove, Auphonic, Hindenburg, ...)
//!      write them; read from the downloaded file or the first bytes of the file on the server
//!
//! Transcript { timed, lang, segments: [{ start, end, speaker, text }] } (start/end in seconds; timed = false: only text without times),
//! from the transcript files of <podcast:transcript>, by preference JSON, WebVTT, SRT, HTML, plain text. Very short pieces (word by word,
//! as in many JSON and VTT files) are joined into readable sections: until the end of a sentence, a change of speaker or about 30 seconds.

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
async fn cached<F, Fut>(core: &Arc<Core>, key: &str, load: F) -> Result<Value>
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
    let res = core.http.get(url).send().await?;
    if !res.status().is_success() {
        bail!("HTTP {}", res.status().as_u16());
    }
    if res.content_length().unwrap_or(0) as usize > MAX_FILE {
        bail!("File too large");
    }
    let mut buf = Vec::new();
    let mut st = res.bytes_stream();
    while let Some(ch) = st.next().await {
        buf.extend_from_slice(&ch?);
        if buf.len() > MAX_FILE {
            bail!("File too large");
        }
    }
    let s = String::from_utf8_lossy(&buf).into_owned();
    Ok(s.strip_prefix('\u{feff}').map(String::from).unwrap_or(s))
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
        .read(move |c| row(c, "SELECT id, audio_url, mime, dl_state, dl_path, chapters_url, chapters_inline, is_video FROM episodes WHERE id=?", [id]))
        .await
    else {
        return vec![];
    };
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
    if is_mp3(crate::db::s(&e, "mime"), crate::db::s(&e, "audio_url")) && crate::db::i(&e, "is_video") == 0 {
        let key = format!("id3:{}", crate::db::s(&e, "audio_url"));
        if let Ok(v) = cached(core, &key, || async { Ok(json!(id3_chapters(core, &e).await?)) }).await {
            return v.as_array().cloned().unwrap_or_default();
        }
    }
    vec![]
}

/* ---------- Transcripts ---------- */

/// Rank of a transcript format (lower = preferred): JSON, WebVTT, SRT, HTML, plain text; 99 = unknown
fn rank(t: &Value) -> usize {
    let ty = t["type"].as_str().filter(|s| !s.is_empty()).or(t["url"].as_str()).unwrap_or("").to_lowercase();
    let pref: [&[&str]; 5] = [&["json"], &["vtt"], &["srt", "subrip"], &["html"], &["plain", "text"]];
    pref.iter().position(|ws| ws.iter().any(|w| ty.contains(w))).unwrap_or(99)
}

/// Time stamp of WebVTT/SRT ('01:02:03.456', '02:03,456') in seconds
fn stamp(s: &str) -> Option<f64> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:(\d+):)?(\d{1,2}):(\d{2})[.,](\d{1,3})").unwrap());
    let m = RE.captures(s)?;
    let n = |i: usize| m.get(i).map(|x| x.as_str().parse::<f64>().unwrap_or(0.0)).unwrap_or(0.0);
    Some(n(1) * 3600.0 + n(2) * 60.0 + n(3) + format!("0.{}", &m[4]).parse::<f64>().unwrap_or(0.0))
}

/// Text without tags, common entities decoded, white space joined
fn clean_text(s: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());
    let t = TAG.replace_all(s, "");
    let t = t.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A transcript segment
fn seg(start: Option<f64>, end: Option<f64>, speaker: &str, text: String) -> Value {
    json!({ "start": start, "end": end, "speaker": speaker, "text": text })
}

/// Cues of WebVTT and SRT: blocks with a time line 'start --> end' and text lines (a voice tag <v Name> names the speaker)
pub fn read_cues(text: &str) -> Vec<Value> {
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n").unwrap());
    static VOICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<v(?:\.[^ >]*)?\s+([^>]+)>").unwrap());
    let text = text.replace('\r', "");
    let mut out = vec![];
    for block in BLOCK.split(&text) {
        let lines: Vec<&str> = block.split('\n').collect();
        let Some(i) = lines.iter().position(|l| l.contains("-->")) else { continue };
        let (a, b) = lines[i].split_once("-->").unwrap_or((lines[i], ""));
        let body = lines[i + 1..].join(" ");
        let speaker = VOICE.captures(&body).map(|m| m[1].trim().to_string()).unwrap_or_default();
        let body = clean_text(&body);
        if let Some(start) = stamp(a)
            && !body.is_empty()
        {
            out.push(seg(Some(start), stamp(b), &speaker, body));
        }
    }
    out
}

/// Podcasting 2.0 JSON transcript: { segments: [{ startTime, endTime, speaker, body }] }
pub fn read_json(text: &str) -> Vec<Value> {
    let Ok(j) = serde_json::from_str::<Value>(text) else { return vec![] };
    let num = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()));
    j["segments"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| {
                    let start = num(&s["startTime"]).filter(|x| x.is_finite())?;
                    let text = clean_text(&match &s["body"] { Value::String(x) => x.clone(), Value::Null => String::new(), o => o.to_string() });
                    (!text.is_empty()).then(|| seg(Some(start), num(&s["endTime"]), s["speaker"].as_str().unwrap_or(""), text))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Untimed text: paragraphs of an HTML page or a text file (at most 5000)
fn read_paragraphs(text: &str, html: bool) -> Vec<Value> {
    static SCRIPTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<script[\s\S]*?</script>|<style[\s\S]*?</style>").unwrap());
    static BREAKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</(p|div|li|h\d)>|<br\s*/?>").unwrap());
    static PARA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\r?\n\s*\r?\n").unwrap());
    let t = if html { BREAKS.replace_all(&SCRIPTS.replace_all(text, ""), "\n\n").into_owned() } else { text.to_string() };
    PARA.split(&t).map(clean_text).filter(|p| !p.is_empty()).take(5000).map(|p| seg(None, None, "", p)).collect()
}

/// Joins short pieces into sections (same speaker, up to the end of a sentence after at least 8 seconds, at most about 30 seconds)
pub fn join(segs: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for s in segs {
        let start = s["start"].as_f64().unwrap_or(0.0);
        if let Some(last) = out.last_mut() {
            let lt = last["text"].as_str().unwrap_or("").to_string();
            let ends = lt.ends_with(['.', '!', '?', '…', '»', '"', '“', '”']);
            let dt = start - last["start"].as_f64().unwrap_or(0.0);
            if last["speaker"] == s["speaker"] && dt < 30.0 && !(ends && dt >= 8.0) {
                last["text"] = json!(format!("{lt} {}", s["text"].as_str().unwrap_or("")));
                if s["end"].as_f64().is_some() {
                    last["end"] = s["end"].clone();
                }
                continue;
            }
        }
        out.push(s);
    }
    out
}

/// Reads one transcript file of the format rank `kind`
fn read_transcript(text: &str, kind: usize, lang: &str) -> Result<Value> {
    let mut segs = match kind {
        0 => read_json(text),
        1 | 2 => read_cues(text),
        _ => read_paragraphs(text, kind == 3),
    };
    // (a file whose type is wrong: look at the content)
    if segs.is_empty() && text.contains("-->") {
        segs = read_cues(text);
    }
    if segs.is_empty() {
        static HTML: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<\w+[^>]*>").unwrap());
        segs = read_paragraphs(text, HTML.is_match(text));
    }
    if segs.is_empty() {
        return Err(anyhow!("empty"));
    }
    let timed = segs.iter().all(|s| s["start"].as_f64().is_some());
    let mut segs = if timed { join(segs) } else { segs };
    segs.truncate(20000);
    Ok(json!({ "timed": timed, "lang": lang, "segments": segs }))
}

/// The transcript of an episode (see the top of this file), or null
pub async fn transcript(core: &Arc<Core>, id: i64) -> Value {
    let Ok(Some(tr)) = core.db.read(move |c| crate::db::one::<String, _>(c, "SELECT transcripts FROM episodes WHERE id=?", [id])).await else {
        return Value::Null;
    };
    let mut list: Vec<Value> = serde_json::from_str::<Vec<Value>>(&tr).unwrap_or_default().into_iter().filter(|t| is_web(t["url"].as_str().unwrap_or(""))).collect();
    list.sort_by_key(rank);
    for t in list {
        let url = t["url"].as_str().unwrap_or("").to_string();
        let r = cached(core, &format!("tr:{url}"), || async {
            let text = get_text(core, &url).await?;
            read_transcript(&text, rank(&t), t["lang"].as_str().unwrap_or(""))
        })
        .await;
        if let Ok(v) = r {
            return v;
        }
    }
    Value::Null
}

/// Removes old entries of the cache (at startup)
pub async fn cleanup(core: &Arc<Core>) {
    let _ = core.db.write(|c| exec(c, "DELETE FROM ext_cache WHERE fetched_at < ?", [now_ms() - CACHE_DAYS * DAY])).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_and_join() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:02.500\n<v Anna>Hello\n\n00:00:02.500 --> 00:00:04.000\n<v Anna>world.\n\n00:00:40.000 --> 00:00:41.000\n<v Ben>Hi &amp; bye";
        let c = read_cues(vtt);
        assert_eq!(c.len(), 3);
        assert_eq!(c[0]["speaker"], "Anna");
        let j = join(c);
        assert_eq!(j.len(), 2);
        assert_eq!(j[0]["text"], "Hello world.");
        assert_eq!(j[0]["end"], 4.0);
        assert_eq!(j[1]["text"], "Hi & bye");
    }

    #[test]
    fn srt_and_json() {
        let srt = "1\r\n00:01:00,500 --> 00:01:02,000\r\nText one\r\n\r\n2\r\n00:01:03,000 --> 00:01:04,000\r\nText two";
        let c = read_cues(srt);
        assert_eq!(c[0]["start"], 60.5);
        let j = read_json(r#"{"segments":[{"startTime":1.5,"endTime":2,"speaker":"A","body":"Hi"},{"startTime":"x","body":"skip"}]}"#);
        assert_eq!(j.len(), 1);
        assert_eq!(j[0]["start"], 1.5);
    }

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
