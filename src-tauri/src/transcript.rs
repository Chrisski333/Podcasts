//! Reading transcript files (Podcasting 2.0 <podcast:transcript>) into the uniform form
//! { timed, repaired, lang, segments: [{ start, end, speaker, text }] } (start/end in seconds; timed = false: only text without times).
//!
//! Many transcript files in the wild are not quite what their format demands. Like the feed reader (see feedparse.rs), this module
//! does not give up on such files but corrects what it can, and marks the result as `repaired` (the UI shows a short note then):
//!
//! - Encoding: a byte order mark (UTF-8 / UTF-16 LE / BE) decides; otherwise UTF-8 if the bytes are valid UTF-8, else the charset of the
//!   server, else Windows-1252 (the usual encoding of older Windows tools) - instead of replacement characters.
//! - Format: the content decides, not the declared type (a WebVTT file served as text/plain or text/html, an SRT file declared as
//!   VTT, JSON as text ...). Line breaks of every kind (\r\n, \r, \n) are accepted.
//! - WebVTT / SRT: cues without blank lines between them, blank lines inside cue texts, cue numbers or identifiers, NOTE/STYLE/REGION
//!   blocks, time stamps without fractions ('00:01:02'), with a colon before the milliseconds ('00:00:01:500'), with more than two
//!   digits for the minutes ('75:02.000'), arrows written as '->', '–>', '→' or HTML-escaped '--&gt;'; inline time stamps
//!   (<00:00:01.500>) and style tags are removed; cues out of order are sorted; repeated text of "rolling" captions (each cue repeats the
//!   line(s) of the one before, as in automatic captions) is removed.
//! - JSON: the segments are searched for (Podcasting 2.0 { segments: [...] }, a bare list, or other containers), the usual other key
//!   names are accepted (start/start_time/begin, end, text/content, speaker/name), times may be numbers, numeric strings or time stamps,
//!   segments made of word lists are joined, times in milliseconds are recognised, trailing commas are tolerated; a missing speaker is
//!   taken over from the segment before (most tools name the speaker only when it changes).
//! - Text and HTML: paragraphs that begin with a time stamp ('00:01:23 Anna: ...', '[01:23] ...', 'Anna (00:01:23): ...', or a line
//!   'Anna  0:03' above the text, as exported by Otter, Descript, Riverside ...) make the transcript timed.
//! - Speaker names written in front of the text ('ANNA: ...', '[Anna] ...') are recognised when the same name occurs repeatedly.
//! - Entities: named and numeric HTML entities (&#8217; &#x2019; &amp;amp; ...) are decoded; only real tags are removed (text such as
//!   'a < b' stays).
//!
//! Very short pieces (word by word, as in many JSON and VTT files) are joined into readable sections: until the end of a sentence, a
//! change of speaker or about 30 seconds (see join).

use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::LazyLock;

/// At most this many sections are kept (the UI shows all of them)
const MAX_SEGMENTS: usize = 20000;

/// Result of reading a transcript file
#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    pub timed: bool,
    /// Errors of the file were corrected (see the top of this file)
    pub repaired: bool,
    pub segments: Vec<Seg>,
}

/// A section of a transcript (start/end in seconds; None for untimed text)
#[derive(Debug, Clone, PartialEq)]
pub struct Seg {
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub speaker: String,
    pub text: String,
}

impl Transcript {
    /// The form sent to the UI and stored in the cache
    pub fn to_json(&self, lang: &str) -> Value {
        let segs: Vec<Value> =
            self.segments.iter().map(|s| json!({ "start": s.start, "end": s.end, "speaker": s.speaker, "text": s.text })).collect();
        json!({ "timed": self.timed, "repaired": self.repaired, "lang": lang, "segments": segs })
    }
}

/* ---------- Encoding ---------- */

/// Text of a downloaded file (see 'Encoding' at the top). Returns the text and whether it was not proper UTF-8 (a repair).
pub fn decode(bytes: &[u8], charset: Option<&str>) -> (String, bool) {
    if let Some((enc, bom)) = encoding_rs::Encoding::for_bom(bytes) {
        let (t, _) = enc.decode_without_bom_handling(&bytes[bom..]);
        // (UTF-16 is allowed by no transcript format, but some Windows tools write it)
        return (t.into_owned(), enc != encoding_rs::UTF_8);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_string(), false);
    }
    let enc = charset
        .and_then(|c| encoding_rs::Encoding::for_label(c.trim().as_bytes()))
        .filter(|e| *e != encoding_rs::UTF_8)
        .unwrap_or(encoding_rs::WINDOWS_1252);
    let (t, _, _) = enc.decode(bytes);
    (t.into_owned(), true)
}

/* ---------- Text helpers ---------- */

/// Decodes named and numeric HTML entities (also doubly escaped ones such as '&amp;#39;')
pub fn decode_entities(s: &str) -> String {
    static ENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(#[0-9]{1,7}|#[xX][0-9a-fA-F]{1,6}|[a-zA-Z][a-zA-Z0-9]{1,8});").unwrap());
    const NAMED: [(&str, &str); 24] = [
        ("amp", "&"), ("lt", "<"), ("gt", ">"), ("quot", "\""), ("apos", "'"), ("nbsp", " "), ("ndash", "–"), ("mdash", "—"),
        ("hellip", "…"), ("lsquo", "‘"), ("rsquo", "’"), ("ldquo", "“"), ("rdquo", "”"), ("laquo", "«"), ("raquo", "»"), ("auml", "ä"),
        ("ouml", "ö"), ("uuml", "ü"), ("Auml", "Ä"), ("Ouml", "Ö"), ("Uuml", "Ü"), ("szlig", "ß"), ("eacute", "é"), ("shy", ""),
    ];
    let mut cur = s.to_string();
    // (twice: '&amp;#39;' becomes '&#39;' and then "'")
    for _ in 0..2 {
        if !cur.contains('&') {
            break;
        }
        cur = ENT
            .replace_all(&cur, |m: &regex::Captures| {
                let e = &m[1];
                let ch = if let Some(hex) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32).map(String::from)
                } else if let Some(dec) = e.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32).map(String::from)
                } else {
                    NAMED.iter().find(|(n, _)| *n == e).map(|(_, v)| v.to_string())
                };
                ch.unwrap_or_else(|| m[0].to_string())
            })
            .into_owned();
    }
    cur
}

/// Text without tags (only real tags: '<b>', '</c.yellow>', '<v Anna>', '<00:00:01.500>' - not 'a < b'), entities decoded, white
/// space joined
pub fn clean_text(s: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?[a-zA-Z][^<>]{0,200}>|<\d{1,2}(?::\d{2}){1,2}(?:[.,]\d{1,3})?>|<!--.*?-->").unwrap());
    let t = TAG.replace_all(s, " ");
    let t = decode_entities(&t);
    let mut out = t.split_whitespace().collect::<Vec<_>>().join(" ");
    // (no space in front of punctuation that a removed tag left behind)
    for p in [" ,", " .", " !", " ?", " ;", " :"] {
        while out.contains(p) {
            out = out.replace(p, &p[1..]);
        }
    }
    out
}

/// A time stamp in seconds: '01:02:03.456', '02:03,456', '1:02:03', '00:00:01:500' (colon before the milliseconds), '75:02.000',
/// '3.5' (seconds), with or without surrounding brackets. None if it is none.
pub fn stamp(s: &str) -> Option<f64> {
    let s = s.trim().trim_matches(|c: char| matches!(c, '[' | ']' | '(' | ')' | '<' | '>'));
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || matches!(c, ':' | '.' | ',')) || !s.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut parts: Vec<&str> = s.split(':').collect();
    // 'hh:mm:ss:fff' - the last part are the milliseconds
    let mut frac: Option<&str> = None;
    if parts.len() == 4 {
        frac = parts.pop();
    }
    if parts.len() > 3 {
        return None;
    }
    let last = parts.pop()?;
    let (sec, f2) = match last.split_once(['.', ',']) {
        Some((a, b)) => (a, Some(b)),
        None => (last, None),
    };
    let frac = frac.or(f2).filter(|f| !f.is_empty());
    let num = |x: &str| x.parse::<f64>().ok();
    let mut t = num(sec)?;
    if !parts.is_empty() && t >= 60.0 {
        return None;
    }
    let mut mul = 60.0;
    for p in parts.iter().rev() {
        t += num(p)? * mul;
        mul *= 60.0;
    }
    if let Some(f) = frac {
        if !f.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        t += format!("0.{f}").parse::<f64>().ok()?;
    }
    t.is_finite().then_some(t)
}

/// One segment
fn seg(start: Option<f64>, end: Option<f64>, speaker: &str, text: String) -> Seg {
    Seg { start, end, speaker: speaker.to_string(), text }
}

/* ---------- WebVTT and SRT ---------- */

/// A time line of a cue: 'start --> end [settings]' (with the tolerated variants of the arrow, see the top)
static TIME_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\[?([0-9][0-9:.,]*)\]?\s*(?:-{1,3}\s?>|[–—]+\s?>|→|=>)\s*\[?([0-9][0-9:.,]*)?\]?(?:\s.*)?$").unwrap());

/// Normalises line breaks and the HTML-escaped arrow
fn lines_of(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n").replace("--&gt;", "-->").replace('\u{2028}', "\n")
}

/// true if the text has at least one cue time line
pub fn has_cues(text: &str) -> bool {
    lines_of(text).lines().any(|l| TIME_LINE.captures(l).is_some_and(|m| stamp(&m[1]).is_some()))
}

/// Cues of WebVTT and SRT (see the top of this file). Returns the segments and whether something had to be corrected.
pub fn read_cues(text: &str) -> (Vec<Seg>, bool) {
    static VOICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<v(?:\.[^ >]*)?\s+([^>]+)>").unwrap());
    let norm = lines_of(text);
    let lines: Vec<&str> = norm.lines().collect();
    let mut repaired = false;
    // (start, end, text lines)
    let mut cues: Vec<(f64, Option<f64>, Vec<String>)> = vec![];
    let mut skip = false; // inside a header / NOTE / STYLE / REGION block
    let mut blank_before = true;
    for (i, raw) in lines.iter().enumerate() {
        let l = raw.trim();
        if l.is_empty() {
            skip = false;
            blank_before = true;
            continue;
        }
        let at_block_start = blank_before;
        blank_before = false;
        if let Some(m) = TIME_LINE.captures(l)
            && let Some(start) = stamp(&m[1])
        {
            skip = false;
            if !raw.contains("-->") {
                repaired = true; // another kind of arrow
            }
            // The line just before is the number / identifier of this cue - unless a blank line separated them (then it is text). In
            // files without blank lines it is taken for the identifier only if it is a number.
            if i > 0 && let Some(c) = cues.last_mut() {
                let prev = lines[i - 1].trim();
                let before_blank = i < 2 || lines[i - 2].trim().is_empty();
                if !prev.is_empty() && (before_blank || prev.chars().all(|c| c.is_ascii_digit())) && c.2.last().is_some_and(|x| x.trim() == prev) {
                    c.2.pop();
                }
                if !before_blank && !prev.is_empty() {
                    repaired = true; // no blank line between the cues
                }
            }
            let end = m.get(2).and_then(|e| stamp(e.as_str()));
            if !m[1].contains(['.', ',']) || m[1].matches(':').count() == 3 {
                repaired = true; // time stamp without fraction / with a colon before the milliseconds
            }
            cues.push((start, end, vec![]));
            continue;
        }
        if at_block_start && (l.starts_with("WEBVTT") || l.starts_with("NOTE") || l.starts_with("STYLE") || l.starts_with("REGION")) {
            skip = true;
            continue;
        }
        if skip {
            continue;
        }
        if let Some(c) = cues.last_mut() {
            // blank line inside a cue text (or text without a time line: belongs to the cue before) - unless the line is the number /
            // identifier of the next cue (a time line follows it; it is taken off again there)
            let next_is_time = lines.get(i + 1).is_some_and(|n| TIME_LINE.captures(n.trim()).is_some_and(|m| stamp(&m[1]).is_some()));
            if at_block_start && !c.2.is_empty() && !next_is_time {
                repaired = true;
            }
            c.2.push(raw.to_string());
        }
    }
    // A cue number at the end of the last cue (there is no time line after it) is no text
    if let Some(c) = cues.last_mut()
        && c.2.len() > 1
        && c.2.last().is_some_and(|x| x.trim().chars().all(|c| c.is_ascii_digit()))
    {
        c.2.pop();
    }
    // Out of order: sort (stable, so cues with the same start keep their order)
    if cues.windows(2).any(|w| w[1].0 < w[0].0) {
        cues.sort_by(|a, b| a.0.total_cmp(&b.0));
        repaired = true;
    }
    // Rolling captions: drop the lines a cue repeats from the end of the one before, and exact repetitions
    let mut out: Vec<Seg> = vec![];
    let mut prev_lines: Vec<String> = vec![];
    let mut prev_text = String::new();
    for (start, end, raw_lines) in cues {
        let speaker = raw_lines.iter().find_map(|l| VOICE.captures(l).map(|m| clean_text(&m[1]))).unwrap_or_default();
        let mut cl: Vec<String> = raw_lines.iter().map(|l| clean_text(l)).filter(|l| !l.is_empty()).collect();
        // longest overlap: the last k lines of the cue before = the first k lines of this one
        let k = (1..=cl.len().min(prev_lines.len())).rev().find(|&k| prev_lines[prev_lines.len() - k..] == cl[..k]).unwrap_or(0);
        let all_lines = cl.clone();
        if k > 0 && k < cl.len() {
            cl.drain(..k);
            repaired = true;
        }
        let mut body = cl.join(" ");
        if body.is_empty() {
            continue;
        }
        if body == prev_text || (k > 0 && k == all_lines.len()) {
            // the same text again (e.g. a 10 ms cue that only repeats the one before)
            if let Some(last) = out.last_mut()
                && let Some(e) = end
            {
                last.end = Some(last.end.map_or(e, |x: f64| x.max(e)));
            }
            repaired = true;
            prev_lines = all_lines;
            continue;
        }
        // a cue that only extends the text of the one before (word by word captions)
        if prev_text.len() >= 8 && body.len() > prev_text.len() && body.starts_with(&prev_text) {
            body = body[prev_text.len()..].trim().to_string();
            repaired = true;
        }
        prev_text = all_lines.join(" ");
        prev_lines = all_lines;
        if !body.is_empty() {
            out.push(seg(Some(start), end, &speaker, body));
        }
    }
    (out, repaired)
}

/* ---------- JSON ---------- */

/// Value of the first of the keys that is present
fn key<'a>(o: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| o.get(*k).filter(|v| !v.is_null()))
}
const START_KEYS: [&str; 8] = ["startTime", "start", "start_time", "begin", "from", "startMs", "start_ms", "ts"];
const END_KEYS: [&str; 6] = ["endTime", "end", "end_time", "to", "endMs", "end_ms"];
const TEXT_KEYS: [&str; 6] = ["body", "text", "content", "transcript", "sentence", "words"];
const SPEAKER_KEYS: [&str; 5] = ["speaker", "speakerName", "speaker_name", "name", "voice"];

/// A time value: number, numeric string or time stamp
fn time_of(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok().or_else(|| stamp(s)))).filter(|x| x.is_finite() && *x >= 0.0)
}

/// The list of segments inside the JSON document: an array of objects with a start time (searched up to 3 levels deep)
fn find_segments(v: &Value, depth: usize) -> Option<&Vec<Value>> {
    if let Some(a) = v.as_array() {
        let good = a.iter().filter(|o| o.is_object() && key(o, &START_KEYS).and_then(time_of).is_some()).count();
        if good > 0 && good * 2 >= a.len() {
            return Some(a);
        }
    }
    if depth == 0 {
        return None;
    }
    if let Some(s) = v.get("segments").and_then(|s| find_segments(s, depth - 1)) {
        return Some(s);
    }
    match v {
        Value::Object(m) => m.values().find_map(|x| find_segments(x, depth - 1)),
        Value::Array(a) => a.iter().find_map(|x| find_segments(x, depth - 1)),
        _ => None,
    }
}

/// Text of a segment: a string, or a list of words ({ word | text | body } or strings)
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => {
            let words: Vec<String> = a
                .iter()
                .filter_map(|w| match w {
                    Value::String(s) => Some(s.clone()),
                    o => key(o, &["word", "text", "body", "punctuated_word"]).and_then(|x| x.as_str()).map(String::from),
                })
                .collect();
            join_words(&words)
        }
        Value::Null => String::new(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Joins words with spaces, without a space in front of punctuation
fn join_words<S: AsRef<str>>(words: &[S]) -> String {
    let mut out = String::new();
    for w in words {
        let w = w.as_ref().trim();
        if w.is_empty() {
            continue;
        }
        if !out.is_empty() && !w.starts_with(['.', ',', '!', '?', ';', ':', '…', ')', '»', '“', '”']) && !out.ends_with(['(', '„', '«']) {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

/// JSON transcript (see the top of this file). Returns None if the text is no JSON with segments.
pub fn read_json(text: &str) -> Option<(Vec<Seg>, bool)> {
    static TRAILING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r",(\s*[}\]])").unwrap());
    let t = text.trim_start_matches('\u{feff}').trim();
    if !t.starts_with(['{', '[']) {
        return None;
    }
    let mut repaired = false;
    let j: Value = match serde_json::from_str(t) {
        Ok(j) => j,
        Err(_) => {
            repaired = true;
            serde_json::from_str(&TRAILING.replace_all(t, "$1")).ok()?
        }
    };
    let list = find_segments(&j, 3)?;
    if !j.get("segments").is_some_and(|s| s.is_array()) {
        repaired = true; // not the Podcasting 2.0 form
    }
    let mut raw: Vec<(f64, Option<f64>, String, String)> = vec![];
    for s in list {
        let Some(start) = key(s, &START_KEYS).and_then(time_of) else { continue };
        let end = key(s, &END_KEYS).and_then(time_of);
        let speaker = key(s, &SPEAKER_KEYS).map(|v| match v {
            Value::String(x) => x.clone(),
            Value::Number(n) => n.to_string(),
            o => key(o, &["name"]).and_then(|x| x.as_str()).unwrap_or("").to_string(),
        });
        let text = clean_text(&key(s, &TEXT_KEYS).map(text_of).unwrap_or_default());
        if !text.is_empty() {
            raw.push((start, end, speaker.unwrap_or_default(), text));
        }
    }
    if raw.is_empty() {
        return None;
    }
    // Times in milliseconds: only whole numbers and a last start beyond 24 hours (or the keys say so)
    let ms_keys = list.iter().any(|s| s.get("startMs").is_some() || s.get("start_ms").is_some());
    let max = raw.iter().map(|r| r.0).fold(0.0, f64::max);
    if ms_keys || (max > 86400.0 && raw.iter().all(|r| r.0.fract() == 0.0)) {
        for r in &mut raw {
            r.0 /= 1000.0;
            r.1 = r.1.map(|e| e / 1000.0);
        }
        repaired |= !ms_keys;
    }
    if raw.windows(2).any(|w| w[1].0 < w[0].0) {
        raw.sort_by(|a, b| a.0.total_cmp(&b.0));
        repaired = true;
    }
    // A missing speaker continues the one before (only if the file names speakers at all)
    let named = raw.iter().any(|r| !r.3.is_empty() && !r.2.is_empty());
    let mut last = String::new();
    let out = raw
        .into_iter()
        .map(|(s, e, sp, tx)| {
            let sp = if sp.trim().is_empty() && named { last.clone() } else { clean_text(&sp) };
            last = sp.clone();
            seg(Some(s), e, &sp, tx)
        })
        .collect();
    Some((out, repaired))
}

/* ---------- Text and HTML ---------- */

/// Paragraphs of an HTML page or a text file (raw, line breaks kept; at most 20000)
fn paragraphs(text: &str, html: bool) -> Vec<String> {
    static SCRIPTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<script[\s\S]*?</script>|<style[\s\S]*?</style>|<head[\s\S]*?</head>").unwrap());
    static BREAKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</(p|div|li|h\d|tr|section|article)>").unwrap());
    static BR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").unwrap());
    static PARA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n").unwrap());
    let t = lines_of(text);
    let t = if html {
        let t = SCRIPTS.replace_all(&t, "");
        // (line breaks of the source mean nothing in HTML; <br> is a line break, the end of a block a new paragraph)
        let t = t.replace('\n', " ");
        let t = BR.replace_all(&t, "\n");
        BREAKS.replace_all(&t, "\n\n").into_owned()
    } else {
        t
    };
    PARA.split(&t).map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).take(MAX_SEGMENTS).collect()
}

/// A paragraph with a time stamp at its start (see the top of this file): (start, speaker, text)
fn timed_paragraph(p: &str) -> Option<(f64, String, String)> {
    // a time stamp: 0:03, 00:01:23, 01:23.5, in brackets or not
    const TS: &str = r"[\[(]?((?:\d{1,2}:)?\d{1,3}:\d{2}(?:[.,]\d{1,3})?)[\])]?";
    static TIME_FIRST: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?s)^{TS}\s*(?:[-–—|:]\s*)?(.*)$")).unwrap());
    static NAME_TIME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"(?s)^([^\n:()\[\]0-9][^\n:()\[\]]{{0,40}}?)\s*[-–|,]?\s*{TS}\s*:?\s*(.*)$")).unwrap());
    let first_line = p.lines().next().unwrap_or("");
    if let Some(m) = TIME_FIRST.captures(p) {
        let rest = m[2].trim();
        // the time stamp alone on the first line, the speaker on the next ('00:01:23\nAnna\ntext') is not guessed
        return Some((stamp(&m[1])?, String::new(), rest.to_string()));
    }
    // 'Anna (00:01:23): text' / 'Anna  0:03\ntext' / 'Anna - 00:01:23 text'
    if first_line.len() <= 80
        && let Some(m) = NAME_TIME.captures(p)
    {
        let name = clean_text(&m[1]);
        if name.split_whitespace().count() <= 5 {
            return Some((stamp(&m[2])?, name, m[3].trim().to_string()));
        }
    }
    None
}

/// Text or HTML (see the top of this file). Returns the segments, whether they are timed and whether that needed a repair.
pub fn read_paragraphs(text: &str, html: bool) -> (Vec<Seg>, bool) {
    let paras = paragraphs(text, html);
    let timed: Vec<Option<(f64, String, String)>> = paras.iter().map(|p| timed_paragraph(p)).collect();
    let n_timed = timed.iter().filter(|t| t.is_some()).count();
    if n_timed >= 2 && n_timed * 2 >= paras.len() {
        // Timed: paragraphs without a time stamp belong to the one before
        let mut out: Vec<Seg> = vec![];
        for (p, t) in paras.iter().zip(timed) {
            match t {
                Some((start, speaker, rest)) => {
                    let txt = clean_text(&rest);
                    // (a paragraph that holds only the speaker and the time: its text follows in the next one)
                    out.push(seg(Some(start), None, &speaker, txt));
                }
                None => {
                    let txt = clean_text(p);
                    match out.last_mut() {
                        Some(last) => last.text = join_words(&[last.text.as_str(), txt.as_str()]),
                        None => out.push(seg(Some(0.0), None, "", txt)),
                    }
                }
            }
        }
        out.retain(|s| !s.text.is_empty());
        if out.windows(2).any(|w| w[1].start < w[0].start) {
            out.sort_by(|a, b| a.start.unwrap_or(0.0).total_cmp(&b.start.unwrap_or(0.0)));
        }
        // the end of a section is the start of the next one
        for i in 1..out.len() {
            let next = out[i].start;
            out[i - 1].end = next;
        }
        return (out, true);
    }
    (paras.iter().map(|p| clean_text(p)).filter(|p| !p.is_empty()).map(|p| seg(None, None, "", p)).collect(), false)
}

/* ---------- Speakers in front of the text ---------- */

/// 'ANNA: text', 'Anna Smith: text', '[Anna] text', '>> Anna: text' at the start of a section: the speaker is taken out of the text
/// when the same name occurs at least twice and such names start at least a fifth of the sections (so that 'Note: ...' or a single
/// 'Achtung: ...' do not count). Returns whether names were found.
fn speakers_in_text(segs: &mut [Seg]) -> bool {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:>>\s*)?(?:\[([^\]\d]{1,40})\]|(\p{Lu}[\p{L}\p{M}.'’-]*(?:\s+[\p{L}\p{M}.'’-]+){0,3}):)\s+(\S.*)$").unwrap());
    if segs.iter().any(|s| !s.speaker.is_empty()) {
        return false;
    }
    let found: Vec<Option<(String, String)>> = segs
        .iter()
        .map(|s| NAME.captures(&s.text).map(|m| (m.get(1).or(m.get(2)).map(|x| x.as_str().trim().to_string()).unwrap_or_default(), m[3].to_string())))
        .collect();
    let mut count: HashMap<&str, usize> = HashMap::new();
    for (n, _) in found.iter().flatten() {
        *count.entry(n.as_str()).or_default() += 1;
    }
    let repeated = |n: &str| count.get(n).is_some_and(|c| *c >= 2);
    let hits = found.iter().flatten().filter(|(n, _)| repeated(n)).count();
    if hits < 2 || hits * 5 < segs.len() {
        return false;
    }
    let names: Vec<Option<(String, String)>> = found.iter().map(|f| f.as_ref().filter(|(n, _)| repeated(n)).cloned()).collect();
    let mut cur = String::new();
    for (s, f) in segs.iter_mut().zip(names) {
        if let Some((n, rest)) = f {
            cur = n;
            s.text = rest;
        }
        s.speaker = cur.clone();
    }
    true
}

/* ---------- Joining ---------- */

/// Joins short pieces into sections (same speaker, up to the end of a sentence after at least 8 seconds, at most about 30 seconds)
pub fn join(segs: Vec<Seg>) -> Vec<Seg> {
    let mut out: Vec<Seg> = vec![];
    for s in segs {
        let start = s.start.unwrap_or(0.0);
        if let Some(last) = out.last_mut() {
            let ends = last.text.ends_with(['.', '!', '?', '…', '»', '"', '“', '”']);
            let dt = start - last.start.unwrap_or(0.0);
            if last.speaker == s.speaker && dt < 30.0 && !(ends && dt >= 8.0) {
                last.text = join_words(&[last.text.as_str(), s.text.as_str()]);
                if s.end.is_some() {
                    last.end = s.end;
                }
                continue;
            }
        }
        out.push(s);
    }
    out
}

/* ---------- Entry point ---------- */

/// Reads a transcript file. `declared` is the format rank of its declared type (0 JSON, 1 WebVTT, 2 SRT, 3 HTML, 4 text, 99 unknown)
/// - only used to notice a wrong declaration; the content decides. None if nothing usable is in it.
pub fn read(text: &str, declared: usize) -> Option<Transcript> {
    static HTML: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<(p|div|span|br|body|html|h\d|li|table)\b[^>]*>").unwrap());
    let mut repaired = false;
    let mut kind = 99;
    let mut segs: Vec<Seg> = vec![];
    if let Some((s, r)) = read_json(text) {
        segs = s;
        repaired = r;
        kind = 0;
    }
    if segs.is_empty() && has_cues(text) {
        let (s, r) = read_cues(text);
        segs = s;
        repaired = r;
        kind = if text.trim_start_matches('\u{feff}').trim_start().starts_with("WEBVTT") { 1 } else { 2 };
    }
    if segs.is_empty() {
        let html = HTML.is_match(text);
        let (s, r) = read_paragraphs(text, html);
        segs = s;
        repaired = r;
        kind = if html { 3 } else { 4 };
    }
    if segs.is_empty() {
        return None;
    }
    // a declared type that does not fit the content (SRT and WebVTT count as one, as do HTML and text)
    let family = |k: usize| match k {
        1 | 2 => 1,
        3 | 4 => 3,
        k => k,
    };
    if declared != 99 && family(declared) != family(kind) {
        repaired = true;
    }
    let timed = segs.iter().all(|s| s.start.is_some());
    if speakers_in_text(&mut segs) {
        repaired = true;
    }
    let mut segs = if timed { join(segs) } else { segs };
    segs.truncate(MAX_SEGMENTS);
    Some(Transcript { timed, repaired, segments: segs })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(t: &Transcript) -> Vec<&str> {
        t.segments.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn stamps() {
        assert_eq!(stamp("01:02:03.456"), Some(3723.456));
        assert_eq!(stamp("02:03,5"), Some(123.5));
        assert_eq!(stamp("00:01:02"), Some(62.0));
        assert_eq!(stamp("00:00:01:500"), Some(1.5));
        assert_eq!(stamp("75:02.000"), Some(4502.0));
        assert_eq!(stamp("[0:03]"), Some(3.0));
        assert_eq!(stamp("3.5"), Some(3.5));
        assert_eq!(stamp("00:61:00"), Some(3660.0));
        assert_eq!(stamp("00:00:75"), None);
        assert_eq!(stamp("abc"), None);
    }

    #[test]
    fn proper_vtt_and_join() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:02.500\n<v Anna>Hello\n\n00:00:02.500 --> 00:00:04.000\n<v Anna>world.\n\n00:00:40.000 --> 00:00:41.000\n<v Ben>Hi &amp; bye";
        let t = read(vtt, 1).unwrap();
        assert!(t.timed && !t.repaired);
        assert_eq!(t.segments.len(), 2);
        assert_eq!(t.segments[0].text, "Hello world.");
        assert_eq!(t.segments[0].speaker, "Anna");
        assert_eq!(t.segments[0].end, Some(4.0));
        assert_eq!(t.segments[1].text, "Hi & bye");
    }

    #[test]
    fn proper_srt_and_json() {
        let srt = "1\r\n00:01:00,500 --> 00:01:02,000\r\nText one\r\n\r\n2\r\n00:01:03,000 --> 00:01:04,000\r\nText two";
        let t = read(srt, 2).unwrap();
        assert!(!t.repaired);
        assert_eq!(t.segments[0].start, Some(60.5));
        assert_eq!(texts(&t), ["Text one Text two"]);
        let j = read(r#"{"segments":[{"startTime":1.5,"endTime":2,"speaker":"A","body":"Hi"},{"startTime":"x","body":"skip"}]}"#, 0).unwrap();
        assert_eq!(j.segments.len(), 1);
        assert_eq!(j.segments[0].start, Some(1.5));
        assert!(!j.repaired);
    }

    #[test]
    fn broken_cues() {
        // no blank lines, cue numbers, no fractions, '->' arrows, numeric entities, Mac line breaks, inline time stamps
        let srt = "1\r00:00:01 -> 00:00:03\rIt&#8217;s <00:00:01.500><c>me</c>\r2\r00:00:03 -> 00:00:05\rand you.\r3\r00:00:20 -> 00:00:22\rBye";
        let t = read(srt, 2).unwrap();
        assert!(t.timed && t.repaired);
        assert_eq!(texts(&t), ["It’s me and you.", "Bye"]);
        assert_eq!(t.segments[1].start, Some(20.0));
        // VTT served as text/html with a blank line inside a cue and a NOTE block
        let vtt = "WEBVTT\nKind: captions\n\nNOTE made by hand\nwith two lines\n\n00:00:05.000 --> 00:00:06.000\nfirst line\n\nsecond line\n\n00:00:01.000 --> 00:00:02.000\nearlier";
        let t = read(vtt, 3).unwrap();
        assert!(t.repaired);
        assert_eq!(t.segments[0].start, Some(1.0)); // sorted
        assert_eq!(texts(&t), ["earlier first line second line"]);
    }

    #[test]
    fn rolling_captions() {
        let vtt = "WEBVTT\n\n00:00:00.000 --> 00:00:02.000\nso today we talk\n\n00:00:02.000 --> 00:00:02.010\nso today we talk\n\n\
                   00:00:02.010 --> 00:00:04.000\nso today we talk\nabout podcasts.\n\n00:00:04.000 --> 00:00:06.000\nabout podcasts.\nThey are great.";
        let t = read(vtt, 1).unwrap();
        assert!(t.repaired);
        assert_eq!(texts(&t), ["so today we talk about podcasts. They are great."]);
    }

    #[test]
    fn json_variants() {
        // a bare list, other key names, time stamps as strings, word lists, trailing comma, speaker only on change
        let j = r#"[{"start":"00:00:01.000","end":"00:00:02.000","speaker":"Anna","words":[{"word":"Hello"},{"word":","},{"word":"you"}]},
                    {"start":"00:00:02.5","text":"there.",},]"#;
        let t = read(j, 0).unwrap();
        assert!(t.repaired);
        assert_eq!(t.segments.len(), 1);
        assert_eq!(t.segments[0].text, "Hello, you there.");
        assert_eq!(t.segments[0].speaker, "Anna");
        // milliseconds
        let j = r#"{"results":{"items":[{"start":1000,"text":"a"},{"start":90000000,"text":"b"}]}}"#;
        let t = read(j, 0).unwrap();
        assert_eq!(t.segments.last().unwrap().start, Some(90000.0));
    }

    #[test]
    fn timed_text_and_speakers() {
        let txt = "Anna  0:03\nHello and welcome.\n\nBen  0:10\nThanks.\n\nAnna  0:45\nLet us start.";
        let t = read(txt, 4).unwrap();
        assert!(t.timed && t.repaired);
        assert_eq!(t.segments.len(), 3);
        assert_eq!(t.segments[1].speaker, "Ben");
        assert_eq!(t.segments[1].start, Some(10.0));
        assert_eq!(t.segments[0].end, Some(10.0));
        let html = "<html><body><p>[00:00:01] ANNA: Hi there.</p><p>[00:00:15] BEN: Hello.</p><p>[00:00:50] ANNA: Bye.</p></body></html>";
        let t = read(html, 3).unwrap();
        assert!(t.timed);
        assert_eq!(t.segments[2].speaker, "ANNA");
        assert_eq!(t.segments[2].text, "Bye.");
        // plain untimed text stays untimed, 'a < b' is no tag
        let t = read("First paragraph with a < b.\n\nSecond.", 4).unwrap();
        assert!(!t.timed && !t.repaired);
        assert_eq!(texts(&t), ["First paragraph with a < b.", "Second."]);
    }

    #[test]
    fn encodings() {
        assert_eq!(decode("Grüße".as_bytes(), None), ("Grüße".to_string(), false));
        assert_eq!(decode(b"Gr\xfc\xdfe", None), ("Grüße".to_string(), true));
        let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain("Hé".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
        assert_eq!(decode(&utf16, None).0, "Hé");
        assert_eq!(decode_entities("&amp;#39;x&#x2019;&uuml;&unknown;"), "'x’ü&unknown;");
    }
}
