//! Reading of feeds: parses podcast feeds (RSS) and OPML files and computes the fingerprint of a feed. Pure functions without access to the
//! database or the network.
//!
//! Many podcast feeds are not well-formed XML. Instead of a strict XML parser (which gives up at the first defect, or silently loses
//! episodes) this module has its own tolerant parser that builds an element tree from whatever it gets:
//!   * text elements (title, description, summary, content:encoded, ... see TEXT_NAMES) are read up to their closing tag as raw text, so
//!     unescaped HTML inside them (<br>, <p>, a '<' in the text, '<?php') can neither break the document nor be mistaken for feed elements
//!   * a closing tag without a matching open element is ignored; elements left open are closed when an outer element closes or at the end
//!     (so a cut-off feed keeps every complete episode)
//!   * attributes with missing or unbalanced quotes or without quotes are read as far as they make sense
//!   * junk before the first tag (byte order mark, PHP warnings), processing instructions, DOCTYPE and comments are skipped; invisible
//!     control characters are removed; a '<' that cannot start a tag is text
//!   * numeric character references and the named HTML entities that feeds use although XML does not know them (&uuml;, &nbsp;, ...) are
//!     decoded

use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::sync::LazyLock;

/* ---------- Element tree ---------- */

/// An element of the parsed document: name (with namespace prefix as written, e.g. 'itunes:image'), attributes and children
#[derive(Debug, Default, Clone)]
pub struct El {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<Node>,
}

/// A child of an element: another element or text (CDATA sections become text as well)
#[derive(Debug, Clone)]
pub enum Node {
    El(El),
    Text(String),
}

impl El {
    /// The first child element with this name
    pub fn child(&self, name: &str) -> Option<&El> {
        self.kids.iter().find_map(|k| match k {
            Node::El(e) if e.name == name => Some(e),
            _ => None,
        })
    }
    /// All child elements with this name
    pub fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a El> + 'a {
        self.kids.iter().filter_map(move |k| match k {
            Node::El(e) if e.name == name => Some(e),
            _ => None,
        })
    }
    /// The text of the element (its direct text, trimmed)
    pub fn text(&self) -> String {
        let mut s = String::new();
        for k in &self.kids {
            if let Node::Text(t) = k {
                s.push_str(t);
            }
        }
        s.trim().to_string()
    }
    /// The text of the child element `name` ('' if it is missing)
    pub fn ctext(&self, name: &str) -> String {
        self.child(name).map(El::text).unwrap_or_default()
    }
    /// An attribute (None if missing)
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// Local names of the text elements whose content is read as raw text (with or without a namespace prefix such as itunes:, media:,
/// googleplay:, dc:, content:)
const TEXT_NAMES: [&str; 15] = [
    "title", "description", "summary", "subtitle", "encoded", "copyright", "author", "creator", "keywords", "managingEditor", "webMaster",
    "link", "guid", "name", "email",
];
fn is_text_el(name: &str) -> bool {
    let local = name.rsplit(':').next().unwrap_or(name);
    TEXT_NAMES.contains(&local)
}

/// Characters that may start a tag name
fn name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}
/// Characters of a tag or attribute name
fn name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b':' | b'.' | b'-')
}

/// Parses a document into an element tree. The returned root is an artificial element (name '') whose children are the top-level
/// elements of the document. Never fails: whatever cannot be read as markup becomes text.
pub fn parse_tree(input: &str) -> El {
    // Invisible control characters that XML does not allow (except tab, line feed and carriage return)
    let clean: String = input.chars().filter(|&c| !(c < ' ' && c != '\t' && c != '\n' && c != '\r') && c != '\u{FFFE}' && c != '\u{FFFF}').collect();
    let s = clean.as_str();
    let b = s.as_bytes();
    let mut stack: Vec<El> = vec![El::default()];
    let mut pos = s.find('<').unwrap_or(s.len());
    let mut text = String::new();
    // Appends pending text to the open element
    fn flush(stack: &mut [El], text: &mut String) {
        if !text.is_empty() {
            let t = decode_entities(text);
            stack.last_mut().unwrap().kids.push(Node::Text(t));
            text.clear();
        }
    }
    // Closes the open element on top of the stack and adds it to its parent
    fn close_top(stack: &mut Vec<El>) {
        if stack.len() > 1 {
            let e = stack.pop().unwrap();
            stack.last_mut().unwrap().kids.push(Node::El(e));
        }
    }
    while pos < b.len() {
        if b[pos] != b'<' {
            let next = s[pos..].find('<').map(|i| pos + i).unwrap_or(b.len());
            text.push_str(&s[pos..next]);
            pos = next;
            continue;
        }
        let rest = &s[pos..];
        if rest.starts_with("<!--") {
            pos = rest.find("-->").map(|i| pos + i + 3).unwrap_or(b.len());
            continue;
        }
        if let Some(body) = rest.strip_prefix("<![CDATA[") {
            // CDATA: literal text. An unclosed section ends before the next closing tag.
            let (content, used) = match body.find("]]>") {
                Some(i) => (&body[..i], 9 + i + 3),
                None => {
                    let i = body.find("</").unwrap_or(body.len());
                    (&body[..i], 9 + i)
                }
            };
            flush(&mut stack, &mut text);
            stack.last_mut().unwrap().kids.push(Node::Text(content.to_string()));
            pos += used;
            continue;
        }
        if rest.starts_with("<?") {
            pos = rest.find("?>").map(|i| pos + i + 2).or_else(|| rest.find('>').map(|i| pos + i + 1)).unwrap_or(b.len());
            continue;
        }
        if rest.starts_with("<!") {
            pos = rest.find('>').map(|i| pos + i + 1).unwrap_or(b.len());
            continue;
        }
        if rest.starts_with("</") {
            let mut j = 2;
            while j < rest.len() && name_char(rest.as_bytes()[j]) {
                j += 1;
            }
            if j == 2 {
                text.push('<');
                pos += 1;
                continue;
            }
            let name = &rest[2..j];
            let end = rest[j..].find('>').map(|i| j + i + 1).unwrap_or(rest.len());
            flush(&mut stack, &mut text);
            // Close up to the matching open element; a closing tag without one is dropped
            if let Some(at) = stack.iter().rposition(|e| e.name == name)
                && at > 0 {
                    while stack.len() > at {
                        close_top(&mut stack);
                    }
                }
            pos += end;
            continue;
        }
        if rest.len() < 2 || !name_start(rest.as_bytes()[1]) {
            // a '<' that cannot start a tag ('a < b') is text
            text.push('<');
            pos += 1;
            continue;
        }
        // Start tag
        let rb = rest.as_bytes();
        let mut j = 1;
        while j < rb.len() && name_char(rb[j]) {
            j += 1;
        }
        let name = rest[1..j].to_string();
        let (attrs, used, self_close) = read_attrs(&rest[j..]);
        flush(&mut stack, &mut text);
        let mut el = El { name: name.clone(), attrs, kids: vec![] };
        pos += j + used;
        if self_close {
            stack.last_mut().unwrap().kids.push(Node::El(el));
            continue;
        }
        if is_text_el(&name) {
            // Raw text up to the closing tag of the same name
            let close = format!("</{name}");
            let after = &s[pos..];
            if let Some(i) = find_close(after, &close) {
                let inner = &after[..i];
                el.kids.push(Node::Text(text_content(inner)));
                let end = after[i..].find('>').map(|k| i + k + 1).unwrap_or(after.len());
                stack.last_mut().unwrap().kids.push(Node::El(el));
                pos += end;
                continue;
            }
        }
        stack.push(el);
    }
    flush(&mut stack, &mut text);
    while stack.len() > 1 {
        close_top(&mut stack);
    }
    stack.pop().unwrap()
}

/// Position of the closing tag `close` ('</name') in `s` that is followed by '>' or white space (not a longer name such as </titles)
fn find_close(s: &str, close: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = s[from..].find(close) {
        let at = from + i;
        let nb = s.as_bytes().get(at + close.len()).copied();
        if nb.is_none() || matches!(nb, Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r')) {
            return Some(at);
        }
        from = at + close.len();
    }
    None
}

/// Content of a text element: if it contains raw markup outside CDATA sections and comments, it is taken literally (the text of the CDATA
/// sections without their wrappers) - like HTML in a description. Otherwise entities are decoded outside the CDATA sections.
fn text_content(inner: &str) -> String {
    static CDATA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!\[CDATA\[(.*?)\]\]>").unwrap());
    static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
    let outside = COMMENT.replace_all(&CDATA.replace_all(inner, ""), "").into_owned();
    if outside.contains('<') {
        return CDATA.replace_all(inner, "$1").replace("<![CDATA[", "");
    }
    // entities outside CDATA, CDATA content literally
    let mut out = String::new();
    let mut last = 0;
    for m in CDATA.captures_iter(inner) {
        let whole = m.get(0).unwrap();
        out += &decode_entities(&COMMENT.replace_all(&inner[last..whole.start()], ""));
        out += m.get(1).unwrap().as_str();
        last = whole.end();
    }
    out += &decode_entities(&COMMENT.replace_all(&inner[last..], ""));
    out
}

/// Reads the attributes of a start tag from `s` (the text right after the tag name). Returns the attributes, the number of bytes up to and
/// including the closing '>' and whether the tag closes itself ('/>'). A value counts as properly quoted only if the closing quote is
/// followed by a space, '/', '>' or the end; otherwise (missing closing quote) the value ends at the next space. Anything that is no
/// attribute is skipped. A '<' outside a value ends the tag (the tag was never closed).
fn read_attrs(s: &str) -> (Vec<(String, String)>, usize, bool) {
    let b = s.as_bytes();
    let mut i = 0;
    let mut attrs = Vec::new();
    let mut self_close = false;
    while i < b.len() {
        let c = b[i];
        if c == b'>' {
            return (attrs, i + 1, self_close);
        }
        if c == b'<' {
            return (attrs, i, self_close);
        }
        if c == b'/' {
            self_close = true;
            i += 1;
            continue;
        }
        if !name_start(c) {
            i += 1;
            continue;
        }
        self_close = false;
        let st = i;
        while i < b.len() && name_char(b[i]) {
            i += 1;
        }
        let name = s[st..i].to_string();
        let mut k = i;
        while k < b.len() && b[k].is_ascii_whitespace() {
            k += 1;
        }
        if k >= b.len() || b[k] != b'=' {
            // attribute without a value (HTML style): ignored
            continue;
        }
        k += 1;
        while k < b.len() && b[k].is_ascii_whitespace() {
            k += 1;
        }
        let val;
        if k < b.len() && (b[k] == b'"' || b[k] == b'\'') {
            let q = b[k];
            // properly quoted: the closing quote before any '<' or '>' and followed by space, '/', '>' or the end
            let mut e = k + 1;
            let mut ok = None;
            while e < b.len() {
                if b[e] == b'<' || b[e] == b'>' {
                    break;
                }
                if b[e] == q {
                    let nb = b.get(e + 1).copied();
                    if nb.is_none() || matches!(nb, Some(b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>')) {
                        ok = Some(e);
                    }
                    break;
                }
                e += 1;
            }
            if let Some(e) = ok {
                val = s[k + 1..e].to_string();
                i = e + 1;
            } else {
                // missing or misplaced closing quote: up to the next space
                let mut e = k + 1;
                while e < b.len() && !b[e].is_ascii_whitespace() && b[e] != b'>' && b[e] != b'<' {
                    e += 1;
                }
                val = s[k + 1..e].trim_end_matches(['"', '\'']).to_string();
                i = e;
            }
        } else {
            let mut e = k;
            while e < b.len() && !b[e].is_ascii_whitespace() && b[e] != b'>' && b[e] != b'<' {
                e += 1;
            }
            // (a slash right before '>' belongs to '/>')
            let mut v = &s[k..e];
            if v.ends_with('/') && b.get(e) == Some(&b'>') {
                v = &v[..v.len() - 1];
                self_close = true;
            }
            val = v.trim_end_matches(['"', '\'']).to_string();
            i = e;
        }
        attrs.push((name, decode_entities(&val)));
    }
    (attrs, b.len(), self_close)
}

/* ---------- Text helpers ---------- */

/// Named entities that occur in feeds (the XML ones, Latin-1 letters and the usual punctuation)
fn entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "amp" => "&", "lt" => "<", "gt" => ">", "quot" => "\"", "apos" => "'", "nbsp" => "\u{a0}", "copy" => "©", "reg" => "®",
        "trade" => "™", "hellip" => "…", "ndash" => "–", "mdash" => "—", "lsquo" => "‘", "rsquo" => "’", "sbquo" => "‚", "ldquo" => "“",
        "rdquo" => "”", "bdquo" => "„", "laquo" => "«", "raquo" => "»", "bull" => "•", "middot" => "·", "euro" => "€", "pound" => "£",
        "yen" => "¥", "cent" => "¢", "sect" => "§", "para" => "¶", "deg" => "°", "plusmn" => "±", "times" => "×", "divide" => "÷",
        "frac12" => "½", "frac14" => "¼", "frac34" => "¾", "iexcl" => "¡", "iquest" => "¿", "szlig" => "ß", "auml" => "ä", "ouml" => "ö",
        "uuml" => "ü", "Auml" => "Ä", "Ouml" => "Ö", "Uuml" => "Ü", "aacute" => "á", "eacute" => "é", "iacute" => "í", "oacute" => "ó",
        "uacute" => "ú", "Aacute" => "Á", "Eacute" => "É", "Iacute" => "Í", "Oacute" => "Ó", "Uacute" => "Ú", "agrave" => "à",
        "egrave" => "è", "igrave" => "ì", "ograve" => "ò", "ugrave" => "ù", "Agrave" => "À", "Egrave" => "È", "acirc" => "â",
        "ecirc" => "ê", "icirc" => "î", "ocirc" => "ô", "ucirc" => "û", "Ecirc" => "Ê", "atilde" => "ã", "otilde" => "õ", "ntilde" => "ñ",
        "Ntilde" => "Ñ", "ccedil" => "ç", "Ccedil" => "Ç", "euml" => "ë", "iuml" => "ï", "yuml" => "ÿ", "aring" => "å", "Aring" => "Å",
        "aelig" => "æ", "AElig" => "Æ", "oslash" => "ø", "Oslash" => "Ø",
        _ => return None,
    })
}

/// Decodes character references (&#8364; / &#x20AC;) and the named entities of `entity`; unknown ones stay as they are
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let end = after.find(';').filter(|&e| e > 0 && e <= 12);
        let mut done = false;
        if let Some(e) = end {
            let name = &after[..e];
            let ch = if let Some(n) = name.strip_prefix('#') {
                let code = if let Some(h) = n.strip_prefix(['x', 'X']) { u32::from_str_radix(h, 16).ok() } else { n.parse::<u32>().ok() };
                code.filter(|&c| c > 0).and_then(char::from_u32).map(String::from)
            } else {
                entity(name).map(String::from)
            };
            if let Some(c) = ch {
                out.push_str(&c);
                rest = &after[e + 1..];
                done = true;
            }
        }
        if !done {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Removes HTML tags, decodes entities and collapses white space (for title, author, copyright, snippet)
pub fn strip_tags(s: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());
    let t = decode_entities(&TAG.replace_all(s, " "));
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Shortens a text to at most `max` characters at a word boundary (never inside a word) and marks the cut with ' […]'
pub fn clip(text: &str, max: usize) -> String {
    let n = text.chars().count();
    if n <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max - 4).collect();
    let mut cut = cut.as_str();
    // last white space followed by the rest of a word: cut there, if that keeps more than half
    if let Some(sp) = cut.rfind(char::is_whitespace)
        && cut[..sp].chars().count() > max / 2 {
            cut = &cut[..sp];
        }
    let cut = cut.trim_end_matches(|c: char| c.is_whitespace() || ",;:–—-".contains(c));
    format!("{cut} […]")
}

/// Longest snippet of an episode description (the episode rows show two lines of it; the UI shortens it to what fits)
pub const SNIP_MAX: usize = 800;

/// A web address (http/https) or None
fn web_url(u: Option<&str>) -> Option<String> {
    let u = u?.trim();
    let l = u.to_ascii_lowercase();
    if (l.starts_with("http://") || l.starts_with("https://")) && !u.chars().any(char::is_whitespace) && u.len() > 8 {
        Some(u.chars().take(2000).collect())
    } else {
        None
    }
}

/// Point in time in seconds with fractions: '3600', '12.5', 'MM:SS(.mmm)', 'HH:MM:SS(.mmm)'; None if not readable
pub fn parse_time(v: &str) -> Option<f64> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+(:\d+){0,2}(\.\d+)?$").unwrap());
    let s = v.trim();
    if !RE.is_match(s) {
        return None;
    }
    Some(s.split(':').fold(0.0, |acc, p| acc * 60.0 + p.parse::<f64>().unwrap_or(0.0)))
}

/// Duration from the feed in seconds: supports '3600', '3600.5' as well as 'MM:SS' and 'HH:MM:SS'
fn parse_duration(v: &str) -> i64 {
    let s = v.trim();
    if s.is_empty() {
        return 0;
    }
    if let Ok(f) = s.parse::<f64>() {
        return f.round() as i64;
    }
    let sec = s.split(':').fold(0.0, |acc, p| acc * 60.0 + p.trim().parse::<f64>().unwrap_or(0.0));
    sec.round() as i64
}

/// Leading integer of a text (like parseInt: '3 ' -> 3, 'x' -> None)
fn parse_int(v: &str) -> Option<i64> {
    let t = v.trim();
    let end = t.char_indices().find(|&(i, c)| !(c.is_ascii_digit() || (i == 0 && (c == '-' || c == '+')))).map(|(i, _)| i).unwrap_or(t.len());
    t[..end].parse().ok().filter(|&n: &i64| n != 0)
}

/// Publication date of a feed (RFC 822/2822 as RSS demands, but also ISO 8601 and the usual variants) in ms since 1970; 0 if not readable
pub fn parse_date(v: &str) -> i64 {
    use chrono::{DateTime, NaiveDateTime};
    let s = v.trim();
    if s.is_empty() {
        return 0;
    }
    if let Ok(d) = DateTime::parse_from_rfc2822(s) {
        return d.timestamp_millis();
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return d.timestamp_millis();
    }
    // Common defects: no weekday or a wrong one, full month names, time zone names that RFC 2822 does not know, missing seconds
    static WD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z]+,?\s+").unwrap());
    let mut t = WD.replace(s, "").to_string();
    for (full, short) in [
        ("January", "Jan"), ("February", "Feb"), ("March", "Mar"), ("April", "Apr"), ("June", "Jun"), ("July", "Jul"), ("August", "Aug"),
        ("September", "Sep"), ("Sept", "Sep"), ("October", "Oct"), ("November", "Nov"), ("December", "Dec"),
    ] {
        t = t.replace(full, short);
    }
    for (name, off) in [
        ("UTC", "+0000"), ("GMT", "+0000"), ("UT", "+0000"), ("Z", "+0000"), ("CEST", "+0200"), ("CET", "+0100"), ("BST", "+0100"),
        ("EDT", "-0400"), ("EST", "-0500"), ("CDT", "-0500"), ("CST", "-0600"), ("MDT", "-0600"), ("MST", "-0700"), ("PDT", "-0700"),
        ("PST", "-0800"), ("AEST", "+1000"), ("AEDT", "+1100"),
    ] {
        if let Some(stripped) = t.strip_suffix(name) {
            t = format!("{} {off}", stripped.trim_end());
            break;
        }
    }
    for f in ["%d %b %Y %H:%M:%S %z", "%d %b %Y %H:%M %z", "%e %b %Y %H:%M:%S %z", "%Y-%m-%d %H:%M:%S %z", "%Y-%m-%dT%H:%M:%S%z"] {
        if let Ok(d) = DateTime::parse_from_str(&t, f) {
            return d.timestamp_millis();
        }
    }
    for f in ["%d %b %Y %H:%M:%S", "%d %b %Y %H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(&t, f) {
            return d.and_utc().timestamp_millis();
        }
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(&t, "%Y-%m-%d").or_else(|_| chrono::NaiveDate::parse_from_str(&t, "%d %b %Y")) {
        return d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp_millis();
    }
    0
}

/* ---------- Podcast feeds ---------- */

/// A person of a show or episode (Podcasting 2.0 <podcast:person role group img href>Name</podcast:person>)
#[derive(Debug, Clone, Serialize)]
pub struct Person {
    pub name: String,
    pub role: String,
    pub group: String,
    pub img: Option<String>,
    pub href: Option<String>,
}

/// A chapter of an episode (start in seconds)
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct Chapter {
    pub start: f64,
    pub title: String,
    pub url: Option<String>,
    pub img: Option<String>,
}

/// A transcript file of an episode (Podcasting 2.0 <podcast:transcript url type language rel/>)
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct Transcript {
    pub url: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub lang: String,
    pub rel: String,
}

/// A link to support a show (Podcasting 2.0 <podcast:funding url="...">Support us</podcast:funding>; a show may give several)
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct Funding {
    pub url: String,
    /// Text of the link as the podcaster wrote it ('' = none, the UI then shows the host name)
    pub text: String,
}

/// A live broadcast of a show (Podcasting 2.0 <podcast:liveItem status start end> in the channel): announced ('pending'), running
/// ('live') or over ('ended'). Its <enclosure> is the stream, <podcast:contentLink href> (or <link>) a page to follow it elsewhere.
/// Live items are not episodes: they are kept apart (table live_items, see db.rs) and replaced with every change of the feed.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct LiveItem {
    pub guid: String,
    pub title: String,
    /// 'pending', 'live' or 'ended'
    pub status: String,
    /// Planned or actual start and end in ms since 1970 (0 = not given)
    pub start: i64,
    pub end: i64,
    /// Address of the stream ('' = none, e.g. only announced) and its MIME type
    pub url: String,
    pub mime: String,
    pub is_video: bool,
    /// Page to follow the broadcast elsewhere (website, video platform)
    pub link: Option<String>,
    pub image: Option<String>,
    pub snippet: String,
}

/// Data of a show from its feed
#[derive(Debug, Clone, Default)]
pub struct Show {
    pub title: String,
    pub author: String,
    pub description: String,
    pub image: Option<String>,
    pub link: Option<String>,
    pub copyright: String,
    pub categories: Vec<String>,
    /// Main part of the language code only, e.g. 'en-US' -> 'en'
    pub language: String,
    /// New address announced by the podcaster when the feed moves (<itunes:new-feed-url>, see refresh_show in feeds.rs)
    pub new_feed_url: Option<String>,
    pub persons: Vec<Person>,
    pub is_video: bool,
    /// Links to support the show (<podcast:funding>)
    pub funding: Vec<Funding>,
    /// Live broadcasts (<podcast:liveItem>)
    pub live: Vec<LiveItem>,
    /// The podcast's own global id (<podcast:guid>, a UUID; '' if missing) - lets other feeds point to it in their podroll
    pub pod_guid: String,
    /// Podcasts this podcast recommends (<podcast:podroll>)
    pub podroll: Vec<PodrollItem>,
    /// The place of the podcast (<podcast:location>, since 3.5.1)
    pub place: Option<Place>,
    /// Its license (<podcast:license>, since 3.5.1)
    pub license: Option<License>,
    /// The schedule the podcast declares (<podcast:updateFrequency>, since 3.5.6; see rhythm.rs)
    pub update_freq: Option<UpdateFreq>,
    /// The cover in a large size (<podcast:images> / <podcast:image>, since 3.5.6; see pick_images) - for Chromecast, the lock screen and
    /// CarPlay; `image` is then the smallest size that is still sharp in the lists
    pub image_big: Option<String>,
}

/// The schedule a podcast declares (Podcasting 2.0, since 3.5.6):
///   <podcast:updateFrequency complete="false" dtstart="2023-04-03T06:00:00.000Z" rrule="FREQ=WEEKLY;BYDAY=MO">Every Monday</podcast:updateFrequency>
/// label = the text (for people), rrule = the recurrence rule of iCalendar (RFC 5545; rhythm.rs understands the usual part of it),
/// dtstart = its start (ms, 0 = none), complete = the podcast is finished, no new episodes will come.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct UpdateFreq {
    pub label: String,
    #[serde(default)]
    pub rrule: String,
    #[serde(default)]
    pub dtstart: i64,
    #[serde(default)]
    pub complete: bool,
}

/// The declared schedule of a channel (the first <podcast:updateFrequency> with a text, a rule or complete="true")
fn update_freq(ch: &El) -> Option<UpdateFreq> {
    let u = ch.child("podcast:updateFrequency")?;
    let label: String = strip_tags(&u.text()).trim().chars().take(120).collect();
    let rrule: String = u.attr("rrule").unwrap_or("").trim().chars().take(300).collect::<String>().to_ascii_uppercase();
    let complete = u.attr("complete").is_some_and(|c| c.trim().eq_ignore_ascii_case("true"));
    let dtstart = u.attr("dtstart").map(|d| parse_date(d.trim())).unwrap_or(0).max(0);
    (!label.is_empty() || !rrule.is_empty() || complete).then_some(UpdateFreq { label, rrule, dtstart, complete })
}

/// The sizes of the cover that a channel or item offers (since 3.5.6): <podcast:images srcset="https://.../a-1500.jpg 1500w, ..."/>
/// (the first form of the namespace) and <podcast:image href="..." width="1500" purpose="artwork"/> (its successor; purposes other than
/// the cover - banners, social media pictures - are left out). Returns (address, width) pairs; sizes without a width are left out.
fn images(el: &El) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = vec![];
    for i in el.children("podcast:images") {
        for part in i.attr("srcset").unwrap_or("").split(',') {
            let mut it = part.split_whitespace();
            let (Some(url), Some(w)) = (it.next(), it.next()) else { continue };
            if let (Some(url), Some(w)) = (web_url(Some(url)), w.strip_suffix(['w', 'W']).and_then(|n| n.parse::<u32>().ok())) {
                out.push((url, w));
            }
        }
    }
    for i in el.children("podcast:image") {
        let purpose = i.attr("purpose").unwrap_or("").to_ascii_lowercase();
        if !purpose.trim().is_empty() && !purpose.split_whitespace().any(|p| p == "artwork") {
            continue;
        }
        if let (Some(url), Some(w)) = (web_url(i.attr("href")), i.attr("width").and_then(|w| w.trim().parse::<u32>().ok())) {
            out.push((url, w));
        }
    }
    out.retain(|(_, w)| (16..=10_000).contains(w));
    out.sort_by_key(|x| x.1);
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// From the offered sizes: (the cover for the lists - the smallest one at least `small` wide, else the largest; the large cover - the
/// smallest one at least `big` wide, else the largest). None if nothing is offered: then the usual cover (itunes:image) stays.
pub fn pick_images(list: &[(String, u32)], small: u32, big: u32) -> Option<(String, String)> {
    let at_least = |n: u32| list.iter().find(|x| x.1 >= n).or(list.last()).map(|x| x.0.clone());
    Some((at_least(small)?, at_least(big)?))
}

/// A place (Podcasting 2.0): <podcast:location rel="subject" geo="geo:30.2672,-97.7431" osm="R113314">Austin, TX</podcast:location>.
/// rel 'creator' = where it was made, else what it is about ('subject', the default). lat/lon from the geo URI (RFC 5870), osm = the
/// OpenStreetMap object (type N/W/R and number, e.g. 'R113314'). name is required.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Place {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub lat: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub lon: Option<f64>,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub osm: String,
    pub rel: String,
}

/// A license (Podcasting 2.0): <podcast:license url="https://...">cc-by-4.0</podcast:license>. name = the identifier or name as given;
/// url = the given address, else for the Creative Commons identifiers of SPDX the address of the license ('' = none known).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct License {
    pub name: String,
    pub url: String,
}

/// A place to discuss an episode (<podcast:socialInteract protocol="activitypub" uri="https://host/@user/123" accountId="@user@host"
/// accountUrl="https://host/@user" priority="1"/>, since 3.5.1). protocol 'disabled' = the podcaster switched comments off.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Social {
    pub protocol: String,
    pub uri: String,
    pub account: String,
    pub priority: i64,
}

/// The place of a channel or item (the first <podcast:location> with a name)
fn place(el: &El) -> Option<Place> {
    let l = el.children("podcast:location").find(|l| !strip_tags(&l.text()).trim().is_empty())?;
    let name: String = strip_tags(&l.text()).trim().chars().take(120).collect();
    // geo:lat,lon[,alt][;params]
    let (mut lat, mut lon) = (None, None);
    if let Some(g) = l.attr("geo").map(str::trim).and_then(|g| g.get(..4).filter(|p| p.eq_ignore_ascii_case("geo:")).map(|_| &g[4..])) {
        let nums: Vec<Option<f64>> = g.split(';').next().unwrap_or("").split(',').take(2).map(|x| x.trim().parse::<f64>().ok()).collect();
        if let [Some(a), Some(b)] = nums[..]
            && (-90.0..=90.0).contains(&a)
            && (-180.0..=180.0).contains(&b)
        {
            (lat, lon) = (Some(a), Some(b));
        }
    }
    let osm = l
        .attr("osm")
        .map(|o| o.trim().split('#').next().unwrap_or("").to_ascii_uppercase())
        .filter(|o| o.len() > 1 && matches!(&o[..1], "N" | "W" | "R") && o[1..].bytes().all(|b| b.is_ascii_digit()) && o.len() < 16)
        .unwrap_or_default();
    let rel = if l.attr("rel").is_some_and(|r| r.trim().eq_ignore_ascii_case("creator")) { "creator" } else { "subject" };
    Some(Place { name, lat, lon, osm, rel: rel.into() })
}

/// The license of a channel or item
fn license(el: &El) -> Option<License> {
    let l = el.child("podcast:license")?;
    let name: String = strip_tags(&l.text()).trim().chars().take(120).collect();
    if name.is_empty() {
        return None;
    }
    let url = web_url(l.attr("url")).unwrap_or_else(|| cc_url(&name));
    Some(License { name, url })
}

/// Address of a Creative Commons license by its SPDX identifier (e.g. 'cc-by-sa-4.0', 'CC0-1.0'); '' for other names
fn cc_url(id: &str) -> String {
    let id = id.trim().to_ascii_lowercase();
    if let Some(v) = id.strip_prefix("cc0-") {
        return if v == "1.0" { "https://creativecommons.org/publicdomain/zero/1.0/".into() } else { String::new() };
    }
    let Some(rest) = id.strip_prefix("cc-") else { return String::new() };
    let Some((kind, ver)) = rest.rsplit_once('-') else { return String::new() };
    let kinds = ["by", "by-sa", "by-nd", "by-nc", "by-nc-sa", "by-nc-nd"];
    if kinds.contains(&kind) && ["1.0", "2.0", "2.5", "3.0", "4.0"].contains(&ver) {
        format!("https://creativecommons.org/licenses/{kind}/{ver}/")
    } else {
        String::new()
    }
}

/// The places to discuss an item, by priority (at most 5; those without a web address are left out unless comments are 'disabled')
fn social(it: &El) -> Vec<Social> {
    let mut out: Vec<Social> = it
        .children("podcast:socialInteract")
        .filter_map(|s| {
            let protocol = s.attr("protocol").unwrap_or("").trim().to_ascii_lowercase();
            let uri = web_url(s.attr("uri")).unwrap_or_default();
            if protocol.is_empty() || (uri.is_empty() && protocol != "disabled") {
                return None;
            }
            let account = s.attr("accountId").unwrap_or("").trim().chars().take(100).collect();
            let priority = s.attr("priority").and_then(|p| p.trim().parse::<i64>().ok()).unwrap_or(i64::MAX);
            Some(Social { protocol: protocol.chars().take(30).collect(), uri, account, priority })
        })
        .take(5)
        .collect();
    out.sort_by_key(|s| s.priority);
    out
}

/// A podcast recommended in the podroll of a feed (<podcast:podroll><podcast:remoteItem feedGuid=".." feedUrl=".."/>). At least one of
/// both is set; the name and cover are looked up when shown (see podroll.rs).
#[derive(Debug, Clone, Default, Serialize, serde::Deserialize, PartialEq)]
pub struct PodrollItem {
    /// <podcast:guid> of the recommended podcast (lower case, '' if not given)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub guid: String,
    /// Feed address of the recommended podcast ('' if not given)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
}

/// An episode from the feed (only entries with an audio/video file)
#[derive(Debug, Clone, Default)]
pub struct Episode {
    pub guid: String,
    pub title: String,
    pub snippet: String,
    pub description: String,
    pub pub_date: i64,
    pub duration: i64,
    pub url: String,
    pub mime: String,
    /// Size of the file in bytes (the length attribute of <enclosure>; 0 = unknown)
    pub len: i64,
    pub is_video: bool,
    pub image: Option<String>,
    pub season: Option<i64>,
    /// Name of the season (<podcast:season name="...">), if the feed gives one
    pub season_name: Option<String>,
    pub episode_no: Option<i64>,
    /// Kind of episode (<itunes:episodeType>): 'trailer', 'bonus' or '' (a normal episode, 'full')
    pub ep_type: String,
    pub chapters_url: Option<String>,
    pub chapters: Vec<Chapter>,
    pub transcripts: Vec<Transcript>,
    pub persons: Vec<Person>,
    /// Other versions of the media file (<podcast:alternateEnclosure>, see alternates.rs)
    pub alternates: Vec<crate::alternates::Alternate>,
    /// Short parts of the episode the podcast recommends (<podcast:soundbite>, since 3.5.0)
    pub soundbites: Vec<Soundbite>,
    /// Place, license and the places to discuss the episode (since 3.5.1)
    pub place: Option<Place>,
    pub license: Option<License>,
    pub social: Vec<Social>,
    /// The episode's own cover in a large size (see Show::image_big; since 3.5.6)
    pub image_big: Option<String>,
}

/// A soundbite (Podcasting 2.0): a short part of an episode that the podcast picked, e.g. for sharing or as a preview:
///   <podcast:soundbite startTime="73.0" duration="60.0">The best moment</podcast:soundbite>
/// start and dur in seconds; title may be empty (the UI then shows the time).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Soundbite {
    pub start: f64,
    pub dur: f64,
    pub title: String,
}

/// The soundbites of an item: only those with a start of at least 0 and a duration of 1 second to 5 minutes (longer ones are no
/// soundbites; the namespace recommends 15 to 120 seconds), sorted by their start, without doubles, at most 20
fn soundbites(it: &El) -> Vec<Soundbite> {
    let mut out: Vec<Soundbite> = Vec::new();
    for s in it.children("podcast:soundbite") {
        let num = |k: &str| s.attr(k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite());
        let (Some(start), Some(dur)) = (num("startTime"), num("duration")) else { continue };
        if start < 0.0 || !(1.0..=300.0).contains(&dur) || out.iter().any(|x| (x.start - start).abs() < 0.5) {
            continue;
        }
        let title: String = strip_tags(&s.text()).trim().chars().take(200).collect();
        out.push(Soundbite { start: (start * 10.0).round() / 10.0, dur: (dur * 10.0).round() / 10.0, title });
        if out.len() >= 20 {
            break;
        }
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

/// A read feed
#[derive(Debug, Clone)]
pub struct Feed {
    pub show: Show,
    pub episodes: Vec<Episode>,
    /// Fingerprint of the feed text (see fingerprint)
    pub hash: String,
}

/// Namespaces of the podcast extensions: feeds may bind them to other prefixes than the usual ones (e.g. xmlns:podcastindex= or
/// xmlns:pi= instead of xmlns:podcast=, xmlns:podlove= instead of xmlns:psc=). The prefixes of a feed are read from the xmlns attributes of
/// rss and channel; elements with another prefix are renamed to the usual name, so that the readers below find them.
fn alias_namespaces(rss: &El, channel: &mut El) {
    let mut aliases: Vec<(String, &str)> = Vec::new();
    for el in [rss, &*channel] {
        for (k, v) in &el.attrs {
            if let Some(pre) = k.strip_prefix("xmlns:") {
                let v = v.to_ascii_lowercase();
                let std = if v.contains("podcastindex.org/namespace/1.0") || v.contains("podcastindex-org/podcast-namespace") {
                    "podcast"
                } else if v.contains("podlove.org/simple-chapters") {
                    "psc"
                } else {
                    continue;
                };
                if pre != std {
                    aliases.push((pre.to_string(), std));
                }
            }
        }
    }
    if aliases.is_empty() {
        return;
    }
    fn walk(el: &mut El, aliases: &[(String, &str)]) {
        for (pre, std) in aliases {
            if let Some(local) = el.name.strip_prefix(&format!("{pre}:")) {
                el.name = format!("{std}:{local}");
                break;
            }
        }
        for k in &mut el.kids {
            if let Node::El(e) = k {
                walk(e, aliases);
            }
        }
    }
    walk(channel, &aliases);
}

/// The people of a channel or item
fn persons(node: &El) -> Vec<Person> {
    node.children("podcast:person")
        .map(|p| Person {
            name: strip_tags(&p.text()).chars().take(200).collect(),
            role: p.attr("role").unwrap_or("host").trim().to_lowercase().chars().take(40).collect(),
            group: p.attr("group").unwrap_or("").trim().to_lowercase().chars().take(40).collect(),
            img: web_url(p.attr("img")),
            href: web_url(p.attr("href")),
        })
        .filter(|p| !p.name.is_empty())
        .take(50)
        .collect()
}

/// The support links of a channel (<podcast:funding>, at most 10, only web addresses)
fn funding(ch: &El) -> Vec<Funding> {
    let mut v: Vec<Funding> = Vec::new();
    for f in ch.children("podcast:funding") {
        if let Some(url) = web_url(f.attr("url"))
            && !v.iter().any(|x| x.url == url)
        {
            v.push(Funding { url, text: strip_tags(&f.text()).chars().take(120).collect() });
        }
    }
    v.truncate(10);
    v
}

/// The podroll of a channel (<podcast:podroll>, at most 30 podcasts): entries of other media types (music, video, ...), without a usable
/// id and doubles are left out
fn podroll(ch: &El) -> Vec<PodrollItem> {
    let mut v: Vec<PodrollItem> = Vec::new();
    for roll in ch.children("podcast:podroll") {
        for it in roll.children("podcast:remoteItem") {
            let medium = it.attr("medium").unwrap_or("podcast").trim().to_ascii_lowercase();
            if !medium.is_empty() && medium != "podcast" {
                continue;
            }
            let guid = it.attr("feedGuid").map(|g| g.trim().to_ascii_lowercase()).filter(|g| is_guid(g)).unwrap_or_default();
            let url = web_url(it.attr("feedUrl")).unwrap_or_default();
            if (guid.is_empty() && url.is_empty()) || v.iter().any(|x| (!guid.is_empty() && x.guid == guid) || (!url.is_empty() && x.url == url)) {
                continue;
            }
            v.push(PodrollItem { guid, url });
        }
    }
    v.truncate(30);
    v
}

/// true if `g` looks like a podcast guid (a UUID: hex digits and hyphens, 32 hex digits)
fn is_guid(g: &str) -> bool {
    g.len() <= 40 && g.chars().all(|c| c.is_ascii_hexdigit() || c == '-') && g.chars().filter(char::is_ascii_hexdigit).count() == 32
}

/// The live broadcasts of a channel (<podcast:liveItem>, at most 20; entries without a valid status are left out). An item without a
/// guid is identified by its stream address, else by title and start.
fn live_items(ch: &El) -> Vec<LiveItem> {
    ch.children("podcast:liveItem")
        .filter_map(|it| {
            let status = it.attr("status").unwrap_or("").trim().to_ascii_lowercase();
            if !matches!(status.as_str(), "pending" | "live" | "ended") {
                return None;
            }
            let (url, mime) = match it.child("enclosure") {
                Some(e) => (web_url(e.attr("url")).unwrap_or_default(), e.attr("type").unwrap_or("").trim().chars().take(60).collect::<String>()),
                None => (String::new(), String::new()),
            };
            let title = strip_tags(&it.ctext("title"));
            let start = parse_date(it.attr("start").unwrap_or(""));
            let guid = [it.ctext("guid").trim().to_string(), url.clone(), format!("{title}@{start}")].into_iter().find(|g| !g.is_empty() && g != "@0")?;
            let desc = if it.ctext("description").is_empty() { it.ctext("itunes:summary") } else { it.ctext("description") };
            Some(LiveItem {
                guid: guid.chars().take(500).collect(),
                title: if title.is_empty() { "(live)".into() } else { title.chars().take(300).collect() },
                status,
                start,
                end: parse_date(it.attr("end").unwrap_or("")),
                is_video: mime.to_ascii_lowercase().starts_with("video/") || video_url(&url),
                url,
                mime,
                link: web_url(it.child("podcast:contentLink").and_then(|c| c.attr("href"))).or_else(|| web_url(Some(&it.ctext("link")))),
                image: it.child("itunes:image").and_then(|i| i.attr("href")).and_then(|h| web_url(Some(h))),
                snippet: clip(&strip_tags(&desc), SNIP_MAX),
            })
        })
        .take(20)
        .collect()
}

/// The transcript files of an item
fn transcripts(it: &El) -> Vec<Transcript> {
    it.children("podcast:transcript")
        .filter_map(|t| {
            Some(Transcript {
                url: web_url(t.attr("url"))?,
                kind: t.attr("type").unwrap_or("").trim().to_lowercase().chars().take(60).collect(),
                lang: t.attr("language").unwrap_or("").trim().to_lowercase().chars().take(20).collect(),
                rel: t.attr("rel").unwrap_or("").trim().to_lowercase().chars().take(20).collect(),
            })
        })
        .take(8)
        .collect()
}

/// Other versions of the media file of an item (Podcasting 2.0):
///   <podcast:alternateEnclosure type="audio/opus" length="7000000" bitrate="32000" height="" lang="" title="Small" codecs="opus">
///     <podcast:source uri="https://example.org/a.opus"/><podcast:source uri="ipfs://..."/>
///   </podcast:alternateEnclosure>
/// Only the first web address of the sources is used (torrents, IPFS etc. cannot be played here); versions without one, and those with the
/// address of the <enclosure> itself (often marked default="true"), are left out. At most 10 versions.
fn alternates(it: &El, main: &str) -> Vec<crate::alternates::Alternate> {
    let num = |v: Option<&str>| v.and_then(|x| x.trim().parse::<f64>().ok()).filter(|x| x.is_finite() && *x > 0.0).map(|x| x as i64).unwrap_or(0);
    let txt = |v: Option<&str>, n: usize| strip_tags(v.unwrap_or("")).trim().chars().take(n).collect::<String>();
    let mut out: Vec<crate::alternates::Alternate> = Vec::new();
    for a in it.children("podcast:alternateEnclosure") {
        let Some(url) = a.children("podcast:source").find_map(|s| web_url(s.attr("uri"))) else { continue };
        if url == main.trim() || out.iter().any(|x| x.url == url) {
            continue;
        }
        out.push(crate::alternates::Alternate {
            url,
            kind: a.attr("type").unwrap_or("").trim().to_ascii_lowercase().chars().take(60).collect(),
            len: num(a.attr("length")),
            bitrate: num(a.attr("bitrate")),
            height: num(a.attr("height")),
            lang: a.attr("lang").unwrap_or("").trim().to_lowercase().split(['-', '_']).next().unwrap_or("").chars().take(8).collect(),
            title: txt(a.attr("title"), 60),
            codecs: txt(a.attr("codecs"), 60).to_ascii_lowercase(),
        });
        if out.len() >= 10 {
            break;
        }
    }
    out
}

/// Podlove Simple Chapters inside the feed: <psc:chapters><psc:chapter start title href image/></psc:chapters>
fn psc_chapters(it: &El) -> Vec<Chapter> {
    let Some(node) = it.child("psc:chapters") else { return vec![] };
    node.children("psc:chapter")
        .filter_map(|c| {
            Some(Chapter {
                start: parse_time(c.attr("start")?)?,
                title: strip_tags(c.attr("title").unwrap_or("")).chars().take(300).collect(),
                url: web_url(c.attr("href")),
                img: web_url(c.attr("image")),
            })
        })
        .take(500)
        .collect()
}

/// Does the address or MIME type belong to a video?
fn video_url(url: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(mp4|m4v|mov|webm|mkv)(\?|$)").unwrap());
    RE.is_match(url)
}

/// Reads show and episodes from the element tree (None if it is not an RSS feed)
fn read_feed(root: &El) -> Option<(Show, Vec<Episode>)> {
    let rss = root.child("rss")?;
    let mut channel = rss.child("channel")?.clone();
    alias_namespaces(rss, &mut channel);
    let ch = &channel;
    let first_nonempty = |a: String, b: String| if a.is_empty() { b } else { a };
    let mut cats: Vec<String> = Vec::new();
    for c in ch.children("itunes:category") {
        let t = c.attr("text").unwrap_or("").trim().to_string();
        if !t.is_empty() && !cats.contains(&t) {
            cats.push(t);
        }
    }
    let mut show = Show {
        title: strip_tags(&ch.ctext("title")),
        author: strip_tags(&first_nonempty(ch.ctext("itunes:author"), ch.ctext("managingEditor"))),
        description: first_nonempty(ch.ctext("itunes:summary"), ch.ctext("description")).chars().take(8000).collect(),
        image: ch
            .child("itunes:image")
            .and_then(|i| i.attr("href"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| ch.child("image").map(|i| i.ctext("url")).filter(|s| !s.is_empty())),
        link: Some(ch.ctext("link")).filter(|s| !s.is_empty()),
        copyright: strip_tags(&first_nonempty(ch.ctext("copyright"), ch.ctext("itunes:copyright"))).chars().take(500).collect(),
        categories: cats,
        language: ch.ctext("language").trim().to_lowercase().split(['-', '_']).next().unwrap_or("").chars().take(8).collect(),
        new_feed_url: Some(ch.ctext("itunes:new-feed-url")).filter(|s| !s.is_empty()),
        persons: persons(ch),
        is_video: false,
        funding: funding(ch),
        live: live_items(ch),
        pod_guid: Some(ch.ctext("podcast:guid").trim().to_ascii_lowercase()).filter(|g| is_guid(g)).unwrap_or_default(),
        podroll: podroll(ch),
        place: place(ch),
        license: license(ch),
        update_freq: update_freq(ch),
        image_big: None,
    };
    // (since 3.5.6: covers in several sizes - the lists get one that is just large enough, see media.rs, which reduces covers to 480 pixels)
    if let Some((small, big)) = pick_images(&images(ch), ART_LIST_W, ART_BIG_W) {
        show.image = Some(small);
        show.image_big = Some(big);
    }
    let mut episodes = Vec::new();
    for it in ch.children("item") {
        let (mut url, mut mime) = match it.child("enclosure") {
            Some(e) => (e.attr("url").unwrap_or("").trim().to_string(), e.attr("type").unwrap_or("").to_string()),
            None => (String::new(), String::new()),
        };
        // (some feeds give 0 or 1 as a placeholder: sizes below 10 kB are treated as unknown)
        let len = it.child("enclosure").and_then(|e| e.attr("length")).and_then(|l| l.trim().parse::<i64>().ok()).filter(|l| *l >= 10_000).unwrap_or(0);
        if url.is_empty()
            && let Some(m) = it.child("media:content") {
                url = m.attr("url").unwrap_or("").trim().to_string();
                mime = m.attr("type").unwrap_or("").to_string();
            }
        if url.is_empty() {
            continue;
        }
        let desc = first_nonempty(first_nonempty(it.ctext("content:encoded"), it.ctext("description")), it.ctext("itunes:summary"));
        let guid = first_nonempty(it.ctext("guid"), url.clone());
        let title = strip_tags(&it.ctext("title"));
        let alts = alternates(it, &url);
        episodes.push(Episode {
            guid,
            title: if title.is_empty() { "(untitled)".into() } else { title },
            snippet: clip(&strip_tags(&desc), SNIP_MAX),
            description: desc.chars().take(30000).collect(),
            pub_date: parse_date(&it.ctext("pubDate")),
            duration: parse_duration(&it.ctext("itunes:duration")),
            is_video: mime.to_ascii_lowercase().starts_with("video/") || video_url(&url),
            url,
            mime,
            len,
            image: it.child("itunes:image").and_then(|i| i.attr("href")).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            // (the season from iTunes, else from Podcasting 2.0 <podcast:season>, which may also name it)
            season: parse_int(&it.ctext("itunes:season")).or_else(|| parse_int(&it.ctext("podcast:season"))),
            season_name: it
                .child("podcast:season")
                .and_then(|x| x.attr("name"))
                .map(|n| strip_tags(n).chars().take(120).collect::<String>())
                .filter(|n| !n.trim().is_empty()),
            episode_no: parse_int(&it.ctext("itunes:episode")).or_else(|| parse_int(&it.ctext("podcast:episode"))),
            ep_type: match it.ctext("itunes:episodeType").trim().to_ascii_lowercase().as_str() {
                t @ ("trailer" | "bonus") => t.to_string(),
                _ => String::new(),
            },
            chapters_url: web_url(it.child("podcast:chapters").and_then(|c| c.attr("url"))),
            chapters: psc_chapters(it),
            transcripts: transcripts(it),
            persons: persons(it),
            alternates: alts,
            soundbites: soundbites(it),
            place: place(it),
            license: license(it),
            social: social(it),
            image_big: None,
        });
        if let Some((small, big)) = pick_images(&images(it), ART_LIST_W, ART_BIG_W)
            && let Some(e) = episodes.last_mut()
        {
            e.image = Some(small);
            e.image_big = Some(big);
        }
    }
    // Video podcast if one of the 5 newest episodes is a video
    show.is_video = episodes.iter().take(5).any(|e| e.is_video);
    Some((show, episodes))
}

/// Fingerprint of a feed: SHA-1 of its text plus PARSER_VERSION. If a feed has the same fingerprint as at its last update, nothing in it
/// changed: it is then neither read nor written again (most feeds do not change between two updates, and most servers do not support
/// conditional requests). PARSER_VERSION is raised whenever the reading of feeds changes, so that every feed is read anew once.
const PARSER_VERSION: &str = "3.5.6";
/// Covers of several sizes (since 3.5.6): the lists need at least this width (the cover cache keeps 480 pixels, see media.rs) ...
const ART_LIST_W: u32 = 480;
/// ... the lock screen, CarPlay and Chromecast this one
const ART_BIG_W: u32 = 1000;
pub fn fingerprint(xml: &str) -> String {
    let mut h = Sha1::new();
    h.update(PARSER_VERSION.as_bytes());
    h.update(xml.as_bytes());
    hex::encode(h.finalize())
}

/// Result of [`read_feed_text`]: the feed, or Unchanged if its fingerprint equals the previous one
pub enum ReadResult {
    Feed(Box<Feed>),
    Unchanged(String),
}

/// Parses an RSS feed. Fails if the text is no podcast feed.
pub fn parse(xml: &str) -> anyhow::Result<Feed> {
    let tree = parse_tree(xml);
    let (show, episodes) = read_feed(&tree).ok_or_else(|| anyhow::anyhow!("Not a valid podcast feed"))?;
    Ok(Feed { show, episodes, hash: fingerprint(xml) })
}

/// Reads a feed unless its fingerprint equals `prev_hash`
pub fn read_feed_text(xml: &str, prev_hash: Option<&str>) -> anyhow::Result<ReadResult> {
    let hash = fingerprint(xml);
    if prev_hash == Some(hash.as_str()) {
        return Ok(ReadResult::Unchanged(hash));
    }
    parse(xml).map(|f| ReadResult::Feed(Box::new(f)))
}

/// An entry of a podcast list (see read_podlist): the episode is found by its guid in the podcast with this feed address or guid
#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    pub feed_url: String,
    pub feed_guid: String,
    pub item_guid: String,
    pub title: String,
}

/// Reads a podcast list (Podcasting 2.0 'podcastL', see playlistshare.rs): an RSS channel with <podcast:medium>podcastL</podcast:medium>
/// whose <podcast:remoteItem feedGuid=".." feedUrl=".." itemGuid=".."/> name episodes of other feeds. Entries without itemGuid name a whole
/// podcast and are left out, as are those without a web feed address and without a feed guid. Returns the title of the list and at most
/// 500 entries (without doubles).
pub fn read_podlist(xml: &str) -> anyhow::Result<(String, Vec<ListItem>)> {
    let tree = parse_tree(xml);
    let rss = tree.child("rss").ok_or_else(|| anyhow::anyhow!("Not a podcast list"))?;
    let mut ch = rss.child("channel").ok_or_else(|| anyhow::anyhow!("Not a podcast list"))?.clone();
    alias_namespaces(rss, &mut ch);
    anyhow::ensure!(ch.ctext("podcast:medium").trim().eq_ignore_ascii_case("podcastL"), "Not a podcast list");
    let mut out: Vec<ListItem> = Vec::new();
    for r in ch.children("podcast:remoteItem") {
        let item_guid = r.attr("itemGuid").unwrap_or("").trim().to_string();
        let feed_url = web_url(r.attr("feedUrl")).unwrap_or_default();
        let feed_guid = r.attr("feedGuid").unwrap_or("").trim().to_ascii_lowercase();
        if item_guid.is_empty() || (feed_url.is_empty() && feed_guid.is_empty()) || item_guid.len() > 1000 {
            continue;
        }
        if out.iter().any(|x| x.item_guid == item_guid && x.feed_url == feed_url && x.feed_guid == feed_guid) {
            continue;
        }
        // (title: not part of the standard; written by this program so that missing episodes can be named)
        let title = strip_tags(r.attr("title").unwrap_or("")).trim().chars().take(300).collect();
        out.push(ListItem { feed_url, feed_guid, item_guid, title });
        if out.len() >= 500 {
            break;
        }
    }
    let title: String = strip_tags(&ch.ctext("title")).trim().chars().take(100).collect();
    Ok((title, out))
}

/// OPML: collects all <outline> entries with a feed address (xmlUrl) - also from nested folders; the spelling of the attribute is handled
/// generously. Returns [{ url, title }].
pub fn parse_outlines(xml: &str) -> anyhow::Result<Vec<Value>> {
    let tree = parse_tree(xml);
    let opml = tree.child("opml").ok_or_else(|| anyhow::anyhow!("Not an OPML file"))?;
    let mut out = Vec::new();
    // (groups, since 3.4.1: the name of the folder outline around a podcast - an outline without a feed address - and the entries of
    // its attribute 'category', comma separated paths like "/News" or "/Science/Space" of which the last part counts)
    fn walk(el: &El, folder: Option<&str>, out: &mut Vec<Value>) {
        for k in &el.kids {
            if let Node::El(e) = k {
                let mut inner = folder;
                if e.name == "outline" {
                    let xu = e.attrs.iter().find(|(n, _)| n.eq_ignore_ascii_case("xmlUrl")).map(|(_, v)| v.clone());
                    if let Some(u) = xu.filter(|u| !u.is_empty()) {
                        let title = e.attr("title").or(e.attr("text")).unwrap_or("");
                        let mut groups: Vec<String> = folder.map(String::from).into_iter().collect();
                        for c in e.attr("category").unwrap_or("").split(',') {
                            if let Some(last) = c.split('/').map(str::trim).rfind(|x| !x.is_empty()) {
                                groups.push(last.to_string());
                            }
                        }
                        out.push(json!({ "url": u, "title": title, "groups": crate::groups::clean(&groups) }));
                    } else {
                        inner = e.attr("text").or(e.attr("title")).filter(|t| !t.trim().is_empty()).or(folder);
                    }
                }
                walk(e, inner, out);
            }
        }
    }
    walk(opml, None, &mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn well_formed_feed() {
        let f = parse(r#"<?xml version="1.0"?><rss xmlns:itunes="x"><channel><title>Show &amp; Co</title><language>de-DE</language>
            <itunes:category text="News"/><itunes:category text="Technology"><itunes:category text="Tech News"/></itunes:category>
            <item><title>Ep 1</title><guid>g1</guid><pubDate>Tue, 03 Jun 2025 10:00:00 GMT</pubDate><itunes:duration>01:02:03</itunes:duration>
            <enclosure url="https://x/a.mp3" type="audio/mpeg" length="1"/><description>&lt;p&gt;Hello &amp;uuml;&lt;/p&gt;</description></item>
            </channel></rss>"#)
        .unwrap();
        assert_eq!(f.show.title, "Show & Co");
        assert_eq!(f.show.language, "de");
        assert_eq!(f.show.categories, vec!["News", "Technology"]);
        assert_eq!(f.episodes.len(), 1);
        let e = &f.episodes[0];
        assert_eq!(e.duration, 3723);
        assert_eq!(e.description, "<p>Hello &uuml;</p>");
        assert_eq!(e.snippet, "Hello ü");
        assert_eq!(e.pub_date, 1748944800000);
    }

    /// Other versions of the media file (<podcast:alternateEnclosure>, also under another prefix) and the size of the main file
    /// Place, license (with the address of a Creative Commons identifier) and the places to discuss an episode
    #[test]
    fn place_license_and_comments() {
        let x = r#"<rss xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel><title>T</title>
            <podcast:location geo="geo:30.2672,-97.7431;u=350" osm="r113314">Austin, TX</podcast:location>
            <podcast:license>CC-BY-SA-4.0</podcast:license>
            <item><title>E</title><enclosure url="https://example.org/a.mp3" type="audio/mpeg"/>
            <podcast:location rel="creator" geo="geo:200,1" osm="X12">Studio</podcast:location>
            <podcast:license url="https://example.org/terms">All rights reserved</podcast:license>
            <podcast:socialInteract protocol="bluesky" uri="https://bsky.app/profile/a/post/1" priority="2"/>
            <podcast:socialInteract protocol="activitypub" uri="https://example.social/@pod/123" accountId="@pod@example.social" priority="1"/>
            <podcast:socialInteract protocol="activitypub" uri="ftp://no"/>
            </item>
            <item><title>F</title><enclosure url="https://example.org/b.mp3" type="audio/mpeg"/><podcast:license>my own</podcast:license>
            <podcast:socialInteract protocol="disabled"/></item></channel></rss>"#;
        let f = parse(x).expect("feed");
        assert_eq!(f.show.place, Some(Place { name: "Austin, TX".into(), lat: Some(30.2672), lon: Some(-97.7431), osm: "R113314".into(), rel: "subject".into() }));
        assert_eq!(f.show.license, Some(License { name: "CC-BY-SA-4.0".into(), url: "https://creativecommons.org/licenses/by-sa/4.0/".into() }));
        let e = &f.episodes[0];
        assert_eq!(e.place, Some(Place { name: "Studio".into(), lat: None, lon: None, osm: String::new(), rel: "creator".into() }));
        assert_eq!(e.license.as_ref().map(|l| l.url.as_str()), Some("https://example.org/terms"));
        assert_eq!(e.social.iter().map(|s| (s.protocol.as_str(), s.account.as_str())).collect::<Vec<_>>(), [("activitypub", "@pod@example.social"), ("bluesky", "")]);
        let e = &f.episodes[1];
        assert_eq!(e.license, Some(License { name: "my own".into(), url: String::new() }));
        assert_eq!(e.social.len(), 1);
        assert_eq!(e.social[0].protocol, "disabled");
        assert_eq!(cc_url("cc0-1.0"), "https://creativecommons.org/publicdomain/zero/1.0/");
        assert_eq!(cc_url("cc-by-9.9"), "");
    }

    #[test]
    fn soundbites_of_an_item() {
        let x = r#"<rss xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel><title>T</title><item><title>E</title>
            <enclosure url="https://example.org/a.mp3" type="audio/mpeg"/>
            <podcast:soundbite startTime="120.25" duration="30"> Second one </podcast:soundbite>
            <podcast:soundbite startTime="5" duration="15"/>
            <podcast:soundbite startTime="5.2" duration="20">Double</podcast:soundbite>
            <podcast:soundbite startTime="9" duration="900">Too long</podcast:soundbite>
            <podcast:soundbite startTime="-3" duration="10">Before the start</podcast:soundbite>
            <podcast:soundbite startTime="x" duration="10">No number</podcast:soundbite>
            </item></channel></rss>"#;
        let f = parse(x).expect("feed");
        let b = &f.episodes[0].soundbites;
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].start, b[0].dur, b[0].title.as_str()), (5.0, 15.0, ""));
        assert_eq!((b[1].start, b[1].dur, b[1].title.as_str()), (120.3, 30.0, "Second one"));
    }

    #[test]
    fn alternate_enclosures() {
        let f = parse(r#"<rss xmlns:pi="https://podcastindex.org/namespace/1.0"><channel><title>T</title>
            <item><title>E</title><enclosure url="https://x/a.mp3" type="audio/mpeg" length="57600000"/>
              <pi:alternateEnclosure type="audio/mpeg" length="57600000" default="true"><pi:source uri="https://x/a.mp3"/></pi:alternateEnclosure>
              <pi:alternateEnclosure type="audio/opus" length="9000000" bitrate="20000.5" title="Small &amp; light" codecs="Opus">
                <pi:source uri="ipfs://abc"/><pi:source uri="https://x/a.opus"/></pi:alternateEnclosure>
              <pi:alternateEnclosure type="video/mp4" height="720" lang="en-US"><pi:source uri="https://x/a.mp4"/></pi:alternateEnclosure>
              <pi:alternateEnclosure type="audio/mpeg"><pi:source uri="magnet:?x"/></pi:alternateEnclosure>
            </item>
            <item><title>F</title><enclosure url="https://x/f.mp3" length="1"/></item></channel></rss>"#)
        .unwrap();
        let a = &f.episodes[0].alternates;
        assert_eq!(a.len(), 2, "the main file itself and the one without a web address are left out");
        assert_eq!((a[0].url.as_str(), a[0].kind.as_str(), a[0].bitrate, a[0].len), ("https://x/a.opus", "audio/opus", 20000, 9000000));
        assert_eq!((a[0].title.as_str(), a[0].codecs.as_str()), ("Small & light", "opus"));
        assert_eq!((a[1].height, a[1].lang.as_str()), (720, "en"));
        assert_eq!(f.episodes[0].len, 57_600_000);
        assert_eq!(f.episodes[1].len, 0, "a placeholder size counts as unknown");
    }

    #[test]
    fn broken_feed() {
        // raw HTML in the description, a stray closing tag, unquoted attribute, cut off at the end
        let f = parse(
            "\u{feff}Warning: junk<rss><channel><title>T</title><item><title>A</title><description>Hi<br>there <b>x</b> a < b</description>\
             </foo><enclosure url=https://x/a.mp3 type=\"audio/mpeg/></item><item><title>B</title><enclosure url=\"https://x/b.mp3\" length=\"1/>\
             </item><item><title>C",
        )
        .unwrap();
        assert_eq!(f.episodes.len(), 2);
        assert_eq!(f.episodes[0].url, "https://x/a.mp3");
        assert_eq!(f.episodes[0].description, "Hi<br>there <b>x</b> a < b");
        assert_eq!(f.episodes[1].url, "https://x/b.mp3");
    }

    #[test]
    fn namespaces_and_chapters() {
        let f = parse(r#"<rss xmlns:pi="https://podcastindex.org/namespace/1.0" xmlns:podlove="http://podlove.org/simple-chapters"><channel><title>T</title>
            <pi:person role="Host" img="https://x/p.jpg">Anna</pi:person>
            <item><enclosure url="https://x/a.mp3"/><podlove:chapters><podlove:chapter start="00:01:02.5" title="Intro"/></podlove:chapters>
            <pi:transcript url="https://x/t.vtt" type="text/vtt"/></item></channel></rss>"#)
        .unwrap();
        assert_eq!(f.show.persons[0].name, "Anna");
        assert_eq!(f.show.persons[0].role, "host");
        assert_eq!(f.episodes[0].chapters[0].start, 62.5);
        assert_eq!(f.episodes[0].transcripts[0].kind, "text/vtt");
    }

    #[test]
    fn opml() {
        let o = parse_outlines(r#"<opml><body><outline text="F"><outline xmlURL="https://a/f" text="A"/></outline></body></opml>"#).unwrap();
        assert_eq!(o.len(), 1);
        assert_eq!(o[0]["url"], "https://a/f");
    }

    #[test]
    fn clip_and_dates() {
        assert_eq!(clip("aaaa bbbb cccc dddd", 12), "aaaa bbb […]");
        assert_eq!(clip("aaaaaaa bbbb cccc dddd", 12), "aaaaaaa […]");
        assert!(parse_date("Mon, 3 Jun 2025 10:00 CEST") > 0);
        assert!(parse_date("2025-06-03T10:00:00Z") > 0);
        assert!(parse_date("Monday, 03 June 2025 10:00:00 +0200") > 0);
    }

    /// Support links (<podcast:funding>) and live broadcasts (<podcast:liveItem>) of a channel, also under another prefix
    #[test]
    fn funding_and_live_items() {
        let xml = r#"<rss xmlns:pi="https://podcastindex.org/namespace/1.0"><channel><title>T</title>
            <pi:funding url="https://example.org/a">Support</pi:funding><pi:funding url="https://example.org/a">Twice</pi:funding>
            <pi:funding url="ftp://x">No web</pi:funding><pi:funding url="https://example.org/b"/>
            <pi:liveItem status="LIVE" start="2025-06-03T10:00:00Z" end="2025-06-03T11:00:00+00:00">
              <title>On air</title><guid>g1</guid><enclosure url="https://s.example.org/live.mp3" type="audio/mpeg"/>
              <pi:contentLink href="https://example.org/watch">Watch</pi:contentLink></pi:liveItem>
            <pi:liveItem status="pending" start="2025-07-01T18:00:00Z"><title>Soon</title><link>https://example.org/soon</link></pi:liveItem>
            <pi:liveItem status="other"><title>Bad</title><guid>g3</guid></pi:liveItem>
            <item><title>E</title><enclosure url="https://example.org/e.mp3" type="audio/mpeg"/></item></channel></rss>"#;
        let f = parse(xml).unwrap();
        assert_eq!(
            f.show.funding,
            vec![Funding { url: "https://example.org/a".into(), text: "Support".into() }, Funding { url: "https://example.org/b".into(), text: String::new() }]
        );
        assert_eq!(f.show.live.len(), 2, "the entry with an unknown state is left out");
        let (a, b) = (&f.show.live[0], &f.show.live[1]);
        assert_eq!((a.guid.as_str(), a.status.as_str(), a.title.as_str()), ("g1", "live", "On air"));
        assert_eq!(a.end - a.start, 3_600_000);
        assert_eq!((a.url.as_str(), a.mime.as_str(), a.link.as_deref()), ("https://s.example.org/live.mp3", "audio/mpeg", Some("https://example.org/watch")));
        // (without guid and stream: identified by title and start; the link from <link>)
        assert_eq!((b.status.as_str(), b.url.as_str(), b.link.as_deref()), ("pending", "", Some("https://example.org/soon")));
        assert!(b.guid.starts_with("Soon@") && b.start > 0);
        assert_eq!(f.episodes.len(), 1, "live items are no episodes");
    }

    /// Podroll (<podcast:podroll>) and the podcast's own guid
    #[test]
    fn podroll_and_guid() {
        let xml = r#"<rss xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel><title>T</title>
            <podcast:guid> 917393E3-1B1E-5CEF-ACE4-EDAA54E1F810 </podcast:guid>
            <podcast:podroll>
              <podcast:remoteItem feedGuid="FBB3A0A0-0000-5000-8000-000000000001" feedUrl="https://example.org/a.xml"/>
              <podcast:remoteItem feedUrl="https://example.org/a.xml"/>
              <podcast:remoteItem feedGuid="fbb3a0a0-0000-5000-8000-000000000002"/>
              <podcast:remoteItem feedGuid="not-a-guid"/>
              <podcast:remoteItem feedUrl="https://example.org/m.xml" medium="music"/>
              <podcast:remoteItem feedUrl="javascript:x"/>
            </podcast:podroll>
            <item><title>E</title><enclosure url="https://example.org/e.mp3" type="audio/mpeg"/></item></channel></rss>"#;
        let f = parse(xml).unwrap();
        assert_eq!(f.show.pod_guid, "917393e3-1b1e-5cef-ace4-edaa54e1f810");
        assert_eq!(
            f.show.podroll,
            vec![
                PodrollItem { guid: "fbb3a0a0-0000-5000-8000-000000000001".into(), url: "https://example.org/a.xml".into() },
                PodrollItem { guid: "fbb3a0a0-0000-5000-8000-000000000002".into(), url: String::new() },
            ]
        );
    }

    #[test]
    fn update_frequency_and_images() {
        let xml = r#"<rss xmlns:podcast="https://podcastindex.org/namespace/1.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel><title>T</title>
            <itunes:image href="https://example.org/cover-3000.jpg"/>
            <podcast:updateFrequency rrule="freq=weekly;byday=mo" dtstart="2025-01-06T06:00:00.000Z">Every Monday</podcast:updateFrequency>
            <podcast:images srcset="https://example.org/a-3000.jpg 3000w, https://example.org/a-600.jpg 600w, https://example.org/a-150.jpg 150w, javascript:x 900w"/>
            <item><title>E</title><enclosure url="https://example.org/e.mp3" type="audio/mpeg"/>
              <podcast:image href="https://example.org/e-banner.jpg" width="1200" purpose="banner"/>
              <podcast:image href="https://example.org/e-400.jpg" width="400" purpose="artwork social"/>
            </item>
            <item><title>F</title><enclosure url="https://example.org/f.mp3" type="audio/mpeg"/><itunes:image href="https://example.org/f.jpg"/></item></channel></rss>"#;
        let f = parse(xml).unwrap();
        let u = f.show.update_freq.clone().unwrap();
        assert_eq!((u.label.as_str(), u.rrule.as_str(), u.complete), ("Every Monday", "FREQ=WEEKLY;BYDAY=MO", false));
        assert_eq!(u.dtstart, 1_736_143_200_000);
        // the lists get the smallest size of at least 480 pixels, the large cover the smallest of at least 1000
        assert_eq!(f.show.image.as_deref(), Some("https://example.org/a-600.jpg"));
        assert_eq!(f.show.image_big.as_deref(), Some("https://example.org/a-3000.jpg"));
        // (only smaller sizes: the largest one; banners are no covers)
        assert_eq!(f.episodes[0].image.as_deref(), Some("https://example.org/e-400.jpg"));
        assert_eq!(f.episodes[0].image_big.as_deref(), Some("https://example.org/e-400.jpg"));
        assert_eq!((f.episodes[1].image.as_deref(), f.episodes[1].image_big.as_deref()), (Some("https://example.org/f.jpg"), None));
        let done = parse(r#"<rss xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel><title>T</title><podcast:updateFrequency complete="true"/></channel></rss>"#).unwrap();
        assert!(done.show.update_freq.unwrap().complete);
    }
}
