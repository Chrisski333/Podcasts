//! Export of notes and bookmarks as Markdown (since 3.5.4): of one episode, of one podcast or of all episodes, to keep them in a notes app
//! (Obsidian, Notion, Logseq, a text editor ...). Only episodes with a note or a bookmark are written. Per episode:
//!
//! ```text
//! ## Episode title
//! *Podcast* · 2026-12-30 · ★★★★☆ · [Link](https://...)
//!
//! The note of the episode (as written, Markdown passes through)
//!
//! - **12:34** - note of the bookmark ([▶](https://.../file.mp3#t=754))
//!   > the sentences of the transcript at that place
//! ```
//!
//! The transcript lines come only from a transcript that is already on this device (in the cache or made with Whisper, see
//! extras::cached_transcript) - the export never loads files from the internet. The heading of the file (the only text in the language of
//! the UI) comes from the UI. Dates are written as YYYY-MM-DD, times as m:ss or h:mm:ss.

use crate::core::Core;
use crate::db::{i, rows, s};
use anyhow::Result;
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::sync::Arc;

/// What is exported: one episode, the episodes of one podcast, or all
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope {
    Episode(i64),
    Show(i64),
    All,
}

impl Scope {
    pub fn of(kind: &str, id: i64) -> Scope {
        match kind {
            "ep" => Scope::Episode(id),
            "show" => Scope::Show(id),
            _ => Scope::All,
        }
    }
}

/// Time in the episode as m:ss or h:mm:ss
pub fn clock(sec: f64) -> String {
    let t = sec.max(0.0).floor() as i64;
    let (h, m, s) = (t / 3600, t / 60 % 60, t % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Only web addresses become links (a local file or a private feed's address with a login is no use in a note)
fn web(u: &str) -> Option<&str> {
    let u = u.trim();
    (u.starts_with("https://") || u.starts_with("http://")).then_some(u)
}

/// Characters that would end a Markdown link text or start a formatting are escaped in titles
fn esc(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    for ch in t.chars() {
        if "\\`*_[]<>#|".contains(ch) {
            out.push('\\');
        }
        out.push(if ch == '\n' || ch == '\r' { ' ' } else { ch });
    }
    out.trim().to_string()
}

/// The text of a timed transcript at `at` seconds: the segment playing then, plus the following ones up to about 200 characters (at most
/// 3 segments). None without a timed transcript or past its end.
pub fn quote_at(tr: &Value, at: f64) -> Option<String> {
    if tr["timed"].as_bool() != Some(true) {
        return None;
    }
    let segs = tr["segments"].as_array()?;
    let k = segs.iter().rposition(|x| x["start"].as_f64().unwrap_or(0.0) <= at + 0.5)?;
    let end = segs[k]["end"].as_f64().unwrap_or(0.0);
    if end > 0.0 && at > end + 30.0 {
        return None; // (far after the last words before a long silence)
    }
    let mut text = String::new();
    for seg in segs[k..].iter().take(3) {
        let t = seg["text"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
        if t.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&t);
        if text.chars().count() >= 200 {
            break;
        }
    }
    (!text.is_empty()).then_some(text)
}

/// The episodes of a scope with a note or a bookmark, with their bookmarks (not deleted ones), in the order of the export: by podcast,
/// then by date
fn episodes(c: &rusqlite::Connection, scope: Scope) -> Result<Vec<(Value, Vec<Value>)>> {
    let (cond, arg) = match scope {
        Scope::Episode(id) => ("e.id=?1", id),
        Scope::Show(id) => ("e.show_id=?1", id),
        Scope::All => ("?1=0", 0),
    };
    let eps = rows(
        c,
        &format!(
            "SELECT e.id, e.title, COALESCE(s.link, '') AS link, e.audio_url, e.pub_date, e.rating, e.note, s.title AS show_title, s.feed_url FROM episodes e
             JOIN shows s ON s.id=e.show_id
             WHERE {cond} AND (e.note <> '' OR EXISTS (SELECT 1 FROM bookmarks b WHERE b.episode_id=e.id AND b.deleted=0))
             ORDER BY s.title COLLATE NOCASE, e.pub_date, e.id"
        ),
        [arg],
    )?;
    let mut out = vec![];
    for e in eps {
        let bms = rows(c, "SELECT at, note FROM bookmarks WHERE episode_id=? AND deleted=0 ORDER BY at", [i(&e, "id")])?;
        out.push((e, bms));
    }
    Ok(out)
}

/// The Markdown text: `heading` = first line (from the UI), `transcripts` = timed transcript per episode id where one is on this device
pub fn markdown(heading: &str, eps: &[(Value, Vec<Value>)], transcripts: &std::collections::HashMap<i64, Value>, today: &str) -> String {
    let mut md = format!("# {}\n\n{today}\n", esc(heading));
    for (e, bms) in eps {
        let id = i(e, "id");
        let _ = write!(md, "\n## {}\n\n", esc(s(e, "title")));
        let mut meta = vec![format!("*{}*", esc(s(e, "show_title")))];
        let pd = i(e, "pub_date");
        if pd > 0
            && let Some(d) = chrono::DateTime::from_timestamp_millis(pd)
        {
            meta.push(d.format("%Y-%m-%d").to_string());
        }
        let r = i(e, "rating").clamp(0, 5) as usize;
        if r > 0 {
            meta.push("★".repeat(r) + &"☆".repeat(5 - r));
        }
        let local = s(e, "feed_url").starts_with("local:");
        // (the web page of the podcast - episodes keep no page of their own)
        if let Some(l) = web(s(e, "link")) {
            meta.push(format!("[Link]({l})"));
        }
        md.push_str(&meta.join(" · "));
        md.push('\n');
        let note = s(e, "note").trim();
        if !note.is_empty() {
            let _ = write!(md, "\n{note}\n");
        }
        if !bms.is_empty() {
            md.push('\n');
        }
        // (the audio address with the time, so that a click plays from there - not for files on this device)
        let audio = if local { None } else { web(s(e, "audio_url")).map(|u| u.split('#').next().unwrap_or(u).to_string()) };
        for b in bms {
            let at = b["at"].as_f64().unwrap_or(0.0);
            let _ = write!(md, "- **{}**", clock(at));
            let bn = s(b, "note").trim().replace('\n', " ");
            if !bn.is_empty() {
                let _ = write!(md, " – {bn}");
            }
            if let Some(u) = &audio {
                let _ = write!(md, " ([▶]({u}#t={}))", at.floor() as i64);
            }
            md.push('\n');
            if let Some(q) = transcripts.get(&id).and_then(|tr| quote_at(tr, at)) {
                let _ = writeln!(md, "  > {q}");
            }
        }
    }
    md
}

/// File name: the episode or podcast for one of them, else 'Podcasts notes'
fn file_name(scope: Scope, eps: &[(Value, Vec<Value>)]) -> String {
    let base = match (scope, eps.first()) {
        (Scope::Episode(_), Some((e, _))) => format!("{} - {}", s(e, "show_title"), s(e, "title")),
        (Scope::Show(_), Some((e, _))) => s(e, "show_title").to_string(),
        _ => "Podcasts notes".to_string(),
    };
    let clean: String = base.chars().map(|ch| if "\\/:*?\"<>|".contains(ch) || ch.is_control() { '_' } else { ch }).collect();
    let clean: String = clean.trim().trim_matches('.').chars().take(120).collect();
    format!("{}.md", if clean.is_empty() { "Podcasts notes" } else { &clean })
}

/// Builds the export of a scope: (file name, Markdown, number of episodes)
pub async fn build(core: &Arc<Core>, scope: Scope, heading: &str) -> Result<(String, String, usize)> {
    let eps = core.db.read(move |c| episodes(c, scope)).await?;
    let mut trs = std::collections::HashMap::new();
    for (e, bms) in &eps {
        if !bms.is_empty() {
            let id = i(e, "id");
            let tr = crate::extras::cached_transcript(core, id).await;
            if tr["timed"].as_bool() == Some(true) {
                trs.insert(id, tr);
            }
        }
    }
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    Ok((file_name(scope, &eps), markdown(heading, &eps, &trs, &today), eps.len()))
}

/// Saves the export in a file the user chooses (on iOS in the folder 'Notes' of the Files app): { name, n }, { n: 0 } if there is
/// nothing to export, null if cancelled
pub async fn export(core: &Arc<Core>, scope: Scope, heading: &str) -> Result<Value> {
    let (name, md, n) = build(core, scope, heading).await?;
    if n == 0 {
        return Ok(json!({ "n": 0 }));
    }
    Ok(match crate::platform::save_bytes(core, "", None, &name, ("Markdown", &["md"]), md.into_bytes(), Some("Notes")).await? {
        Some(f) => json!({ "name": f, "n": n }),
        None => Value::Null,
    })
}

/// Saves the picture of a quote (since 3.5.4, made in the UI with a canvas, see shareQuote in app.js): `png_b64` = the PNG as Base64 (an
/// optional 'data:image/png;base64,' in front is ignored), `name` = proposed file name. Only PNG files up to 8 MB are accepted. On iOS the
/// file goes to the folder 'Quotes' of the Files app. Returns { name } or null if cancelled.
pub async fn save_quote_image(core: &Arc<Core>, png_b64: &str, name: &str) -> Result<Value> {
    use base64::Engine as _;
    let b64 = png_b64.split_once("base64,").map_or(png_b64, |(_, d)| d);
    anyhow::ensure!(b64.len() <= 11_200_000, "too large");
    let data = base64::engine::general_purpose::STANDARD.decode(b64.trim())?;
    anyhow::ensure!(data.starts_with(b"\x89PNG\r\n\x1a\n"), "no PNG");
    let clean: String = name.chars().map(|ch| if "\\/:*?\"<>|".contains(ch) || ch.is_control() { '_' } else { ch }).take(120).collect();
    let clean = clean.trim().trim_matches('.');
    let file = format!("{}.png", if clean.is_empty() { "Quote" } else { clean });
    Ok(match crate::platform::save_bytes(core, "", None, &file, ("PNG", &["png"]), data, Some("Quotes")).await? {
        Some(f) => json!({ "name": f }),
        None => Value::Null,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_and_escape() {
        assert_eq!(clock(5.9), "0:05");
        assert_eq!(clock(754.2), "12:34");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(esc("A [b] *c*\nd"), "A \\[b\\] \\*c\\* d");
    }

    #[test]
    fn quotes_from_transcripts() {
        let tr = json!({ "timed": true, "segments": [
            { "start": 0.0, "end": 4.0, "text": "Hello and welcome." },
            { "start": 4.0, "end": 9.0, "text": "Today:   gardens." },
            { "start": 9.0, "end": 12.0, "text": "Let us start." },
            { "start": 12.0, "end": 15.0, "text": "Fourth." } ] });
        assert_eq!(quote_at(&tr, 5.0).unwrap(), "Today: gardens. Let us start. Fourth.");
        assert_eq!(quote_at(&tr, 0.0).unwrap(), "Hello and welcome. Today: gardens. Let us start.");
        assert_eq!(quote_at(&tr, 100.0), None, "long after the end");
        assert_eq!(quote_at(&json!({ "timed": false, "segments": [] }), 1.0), None);
    }

    #[test]
    fn markdown_layout() {
        let e = json!({ "id": 7, "title": "Episode *one*", "link": "https://example.org/1", "audio_url": "https://example.org/1.mp3#x",
            "pub_date": 1_767_052_800_000_i64, "rating": 4, "note": "My note\n\n- a list", "show_title": "Show", "feed_url": "https://example.org/f" });
        let bms = vec![json!({ "at": 754.6, "note": "good point" }), json!({ "at": 10.0, "note": "" })];
        let mut trs = std::collections::HashMap::new();
        trs.insert(7, json!({ "timed": true, "segments": [{ "start": 750.0, "end": 760.0, "text": "The quote." }] }));
        let md = markdown("Notes", &[(e, bms)], &trs, "2026-12-31");
        assert_eq!(
            md,
            "# Notes\n\n2026-12-31\n\n## Episode \\*one\\*\n\n*Show* · 2025-12-30 · ★★★★☆ · [Link](https://example.org/1)\n\nMy note\n\n- a list\n\n\
             - **12:34** – good point ([▶](https://example.org/1.mp3#t=754))\n  > The quote.\n\
             - **0:10** ([▶](https://example.org/1.mp3#t=10))\n"
        );
        // (a local file: no audio link)
        let l = json!({ "id": 8, "title": "File", "link": "", "audio_url": "local:/x/a.mp3", "pub_date": 0, "rating": 0, "note": "",
            "show_title": "Book", "feed_url": "local:/x" });
        let md = markdown("N", &[(l, vec![json!({ "at": 3.0, "note": "n" })])], &Default::default(), "d");
        assert!(md.ends_with("## File\n\n*Book*\n\n- **0:03** – n\n"), "{md}");
    }
}
