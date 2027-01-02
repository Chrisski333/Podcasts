//! Loading and storing of feeds: network requests with redirect tracking, character encoding, writing shows and episodes into the
//! database, duplicate detection, subscribing, updating a show, moved and unreachable feeds.

use crate::core::{now_ms, Core};
use crate::db::{self, exec, one, row, tx};
use crate::feedparse::{self, Feed, ReadResult};
use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

/// Result of loading a feed
pub struct Fetched {
    /// The server answered 304 (conditional request: the feed did not change)
    pub not_modified: bool,
    pub text: String,
    pub etag: Option<String>,
    pub lm: Option<String>,
    /// The new address if the feed was reached only through permanent redirects (301/308 on every step), otherwise None
    pub moved_to: Option<String>,
}

/// Is `u` an http(s) address?
pub fn is_web(u: &str) -> bool {
    let l = u.trim_start().to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://")
}

/// Loads a feed (conditionally with ETag / Last-Modified if given). Redirects are followed here one by one (at most 10) so that their status
/// codes are known. The whole request may take at most 30 seconds.
///
/// Private feeds (see auth.rs): the login of the feed is sent to the host of the feed (also after a redirect to the same host). An answer
/// 401 gives the error 'AUTH_REQUIRED' (no login known) or 'AUTH_FAILED' (the login was refused) - the UI then asks for the login.
pub async fn fetch_feed(core: &Arc<Core>, url: &str, cond: Option<(Option<String>, Option<String>)>) -> Result<Fetched> {
    let login = crate::auth::for_url(core, url).await;
    let first = url.to_string();
    let fut = async {
        let mut url = url.to_string();
        let mut hops: Vec<(u16, String)> = Vec::new();
        loop {
            let mut req = core.http_feed.get(&url).header("Accept", "application/rss+xml, application/xml, text/xml, */*");
            let sent = login.as_ref().filter(|_| crate::auth::may_send(&first, &url, false));
            if let Some((u, p)) = sent {
                req = req.basic_auth(u, Some(p));
            }
            if let Some((etag, lm)) = &cond {
                if let Some(e) = etag {
                    req = req.header("If-None-Match", e);
                }
                if let Some(l) = lm {
                    req = req.header("If-Modified-Since", l);
                }
            }
            let res = req.send().await.map_err(|e| anyhow!(net_error(&e)))?;
            let st = res.status().as_u16();
            if (300..400).contains(&st) && st != 304 {
                let loc = res.headers().get("location").and_then(|v| v.to_str().ok()).ok_or_else(|| anyhow!("HTTP {st}"))?;
                let next = url::Url::parse(&url)?.join(loc)?.to_string();
                hops.push((st, next.clone()));
                if hops.len() > 10 {
                    bail!("Too many redirects");
                }
                url = next;
                continue;
            }
            let moved_to = if !hops.is_empty() && hops.iter().all(|(c, _)| *c == 301 || *c == 308) { hops.last().map(|h| h.1.clone()) } else { None };
            if st == 304 {
                return Ok(Fetched { not_modified: true, text: String::new(), etag: None, lm: None, moved_to });
            }
            if st == 401 {
                bail!(if sent.is_some() { "AUTH_FAILED" } else { "AUTH_REQUIRED" });
            }
            if !(200..300).contains(&st) {
                bail!("HTTP {st}");
            }
            let h = |k: &str| res.headers().get(k).and_then(|v| v.to_str().ok()).map(String::from);
            let (etag, lm, ct) = (h("etag"), h("last-modified"), h("content-type"));
            let body = res.bytes().await.map_err(|e| anyhow!(net_error(&e)))?;
            return Ok(Fetched { not_modified: false, text: decode_feed(&body, ct.as_deref()), etag, lm, moved_to });
        }
    };
    tokio::time::timeout(Duration::from_secs(30), fut).await.map_err(|_| anyhow!("Timeout"))?
}

/// Readable text of a network error. A host that cannot be resolved is named 'NAME_NOT_RESOLVED' (such a feed is gone for good,
/// see PERMANENT_ERR).
pub fn net_error(e: &reqwest::Error) -> String {
    let mut src: Option<&dyn std::error::Error> = Some(e);
    let mut all = String::new();
    while let Some(s) = src {
        all += &s.to_string();
        all += " ";
        src = s.source();
    }
    let l = all.to_lowercase();
    if l.contains("dns error") || l.contains("failed to lookup address") || l.contains("name or service not known") || l.contains("no such host") {
        return "NAME_NOT_RESOLVED".into();
    }
    if e.is_timeout() {
        return "Timeout".into();
    }
    all.trim().chars().take(300).collect()
}

/// Turns the bytes of a feed into text in the right character encoding. Order: byte order mark, UTF-16 without a mark (recognised by '<'
/// followed by a zero byte), the charset of the Content-Type header, the encoding of the XML declaration, otherwise UTF-8.
/// Many servers declare ISO-8859-1/Windows-1252 although the feed is UTF-8: a declared single-byte encoding is therefore only used if the
/// bytes are not valid UTF-8.
pub fn decode_feed(buf: &[u8], content_type: Option<&str>) -> String {
    use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8};
    if buf.starts_with(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(&buf[3..]).into_owned();
    }
    if buf.starts_with(&[0xff, 0xfe]) {
        return UTF_16LE.decode_without_bom_handling(&buf[2..]).0.into_owned();
    }
    if buf.starts_with(&[0xfe, 0xff]) {
        return UTF_16BE.decode_without_bom_handling(&buf[2..]).0.into_owned();
    }
    if buf.starts_with(&[0x3c, 0, 0x3f, 0]) {
        return UTF_16LE.decode_without_bom_handling(buf).0.into_owned();
    }
    if buf.starts_with(&[0, 0x3c, 0, 0x3f]) {
        return UTF_16BE.decode_without_bom_handling(buf).0.into_owned();
    }
    let from_header = content_type.and_then(|ct| {
        let l = ct.to_lowercase();
        let i = l.find("charset")?;
        let rest = l[i + 7..].trim_start().strip_prefix('=')?.trim_start().trim_start_matches('"');
        Some(rest.chars().take_while(|c| c.is_alphanumeric() || "._:-".contains(*c)).collect::<String>())
    });
    let from_decl = {
        let head: String = buf.iter().take(300).map(|&b| b as char).collect();
        let l = head.to_lowercase();
        l.trim_start().starts_with("<?xml").then(|| {
            let i = l.find("encoding")?;
            let rest = l[i + 8..].trim_start().strip_prefix('=')?.trim_start().trim_start_matches(['"', '\'']);
            Some(rest.chars().take_while(|c| c.is_alphanumeric() || "._:-".contains(*c)).collect::<String>())
        }).flatten()
    };
    let label = from_header.filter(|s| !s.is_empty()).or(from_decl.filter(|s| !s.is_empty())).unwrap_or_else(|| "utf-8".into());
    if label != "utf-8" && label != "utf8" {
        if let Ok(s) = std::str::from_utf8(buf) {
            return s.to_string(); // valid UTF-8: the declaration is wrong
        }
        if !label.starts_with("utf-16") && !label.starts_with("utf16")
            && let Some(enc) = Encoding::for_label(label.as_bytes()) {
                return enc.decode_without_bom_handling(buf).0.into_owned();
            }
    }
    UTF_8.decode_without_bom_handling(buf).0.into_owned()
}

/// user_edits is a JSON object { field: true } of the fields changed by the user; on errors nothing counts as changed
pub fn parse_edits(j: Option<&str>) -> serde_json::Map<String, Value> {
    j.and_then(|t| serde_json::from_str::<Value>(t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// Normalises a feed URL for comparison: no scheme, no leading "www.", no trailing slash, lower case (host with the port if it is not the
/// default one)
pub fn norm_url(u: &str) -> String {
    let t = u.trim();
    match url::Url::parse(t) {
        Ok(x) if x.host_str().is_some() => {
            let host = x.host_str().unwrap_or("");
            let host = host.strip_prefix("www.").unwrap_or(host);
            let port = x.port().map(|p| format!(":{p}")).unwrap_or_default();
            let path = x.path().trim_end_matches('/');
            let q = x.query().filter(|q| !q.is_empty()).map(|q| format!("?{q}")).unwrap_or_default();
            format!("{host}{port}{path}{q}").to_lowercase()
        }
        _ => t.to_lowercase(),
    }
}

/// Normalise title/author for comparison: lower case, collapse whitespace
fn norm_name(s: &str) -> String {
    s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Looks among the subscribed shows for one with the same (normalised) feed URL: (id, title)
pub fn find_subscribed_by_url(c: &Connection, url: &str) -> Result<Option<(i64, String)>> {
    let n = norm_url(url);
    let mut st = c.prepare_cached("SELECT id, title, feed_url FROM shows WHERE subscribed=1")?;
    let mut rs = st.query([])?;
    while let Some(r) = rs.next()? {
        if norm_url(&r.get::<_, String>(2)?) == n {
            return Ok(Some((r.get(0)?, r.get(1)?)));
        }
    }
    Ok(None)
}

/// The same podcast under another feed URL (e.g. a redirect through a feed service): same title + author
pub fn find_subscribed_by_name(c: &Connection, title: &str, author: &str, except: i64) -> Result<Option<(i64, String)>> {
    let t = norm_name(title);
    if t.is_empty() {
        return Ok(None);
    }
    let a = norm_name(author);
    let mut st = c.prepare_cached("SELECT id, title, COALESCE(author, '') FROM shows WHERE subscribed=1")?;
    let mut rs = st.query([])?;
    while let Some(r) = rs.next()? {
        let id: i64 = r.get(0)?;
        let title: String = r.get(1)?;
        if id != except && norm_name(&title) == t && norm_name(&r.get::<_, String>(2)?) == a {
            return Ok(Some((id, title)));
        }
    }
    Ok(None)
}

/// Uniform result for 'already subscribed': the existing show is returned instead of creating a new one
fn dup_result(d: (i64, String)) -> Value {
    json!({ "duplicate": true, "showId": d.0, "title": d.1 })
}

/// Writes the show and episodes of a parsed feed in one database transaction (all or nothing).
///   - If the show (same feed URL) does not exist yet, it is created.
///   - Fields manually changed by the user (see user_edits) are NOT overwritten with feed values.
///   - Episodes are inserted/updated via UPSERT (unique by show_id + guid); playback position and downloads are preserved.
///   - The people of the show and its episodes (table people) are replaced as a whole.
///   - The podroll and the podcast's guid (shows.podroll, shows.pod_guid) are taken over as they are.
///   - The live broadcasts (table live_items) and support links (shows.funding) follow the feed: live items no longer in the feed are
///     removed, the others keep their id (so that a running live stream, played through the media server by that id, goes on).
///
/// Returns (show id, ids of the newly added episodes).
/// JSON of an optional value ('' for none) - for the columns place and license
fn opt_json<T: serde::Serialize>(v: &Option<T>) -> Result<String> {
    Ok(match v {
        Some(v) => serde_json::to_string(v)?,
        None => String::new(),
    })
}

pub fn apply_feed(c: &Connection, feed_url: &str, f: &Feed, etag: Option<&str>, lm: Option<&str>, subscribe: bool) -> Result<(i64, Vec<i64>)> {
    let now = now_ms();
    tx(c, |c| {
        let mut r = row(c, "SELECT id, subscribed, user_edits, title, author, description, language, copyright, cats FROM shows WHERE feed_url = ?", [feed_url])?;
        if r.is_none() {
            exec(c, "INSERT INTO shows(feed_url, added_at) VALUES(?, ?)", params![feed_url, now])?;
            r = Some(json!({ "id": c.last_insert_rowid(), "subscribed": 0 }));
        }
        let r = r.unwrap();
        let id = db::i(&r, "id");
        let ed = parse_edits(r.get("user_edits").and_then(Value::as_str));
        let keep = |k: &str, v: &str| -> String { if ed.contains_key(k) { db::s(&r, k).to_string() } else { v.to_string() } };
        let s = &f.show;
        let cats = if ed.contains_key("cats") { db::s(&r, "cats").to_string() } else { serde_json::to_string(&s.categories)? };
        let sub = if subscribe { 1 } else { db::i(&r, "subscribed") };
        exec(
            c,
            "UPDATE shows SET title=?, author=?, description=?, image_url=?, link=?, cats=?, language=?, copyright=?, is_video=?, subscribed=?,
               added_at=CASE WHEN ?=1 AND subscribed=0 THEN ? ELSE added_at END, last_refresh=?, etag=?, last_modified=?, funding=?, pod_guid=?, podroll=?, place=?, license=?,
               update_freq=?, image_big=? WHERE id=?",
            params![
                keep("title", &s.title), keep("author", &s.author), keep("description", &s.description), s.image, s.link, cats,
                keep("language", &s.language), keep("copyright", &s.copyright), s.is_video as i64, sub, sub, now, now, etag, lm,
                serde_json::to_string(&s.funding)?, s.pod_guid, serde_json::to_string(&s.podroll)?, opt_json(&s.place)?, opt_json(&s.license)?,
                opt_json(&s.update_freq)?, s.image_big.clone().unwrap_or_default(), id
            ],
        )?;
        // Live broadcasts: those no longer in the feed are removed, the others updated or added (by guid, keeping their id)
        let guids = serde_json::to_string(&s.live.iter().map(|l| l.guid.as_str()).collect::<Vec<_>>())?;
        exec(c, "DELETE FROM live_items WHERE show_id=? AND guid NOT IN (SELECT value FROM json_each(?))", params![id, guids])?;
        {
            let mut ins = c.prepare_cached(
                "INSERT INTO live_items(show_id, guid, title, status, start_at, end_at, url, mime, is_video, link, image_url, snippet)
                 VALUES(?,?,?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(show_id, guid) DO UPDATE SET title=excluded.title, status=excluded.status, start_at=excluded.start_at,
                   end_at=excluded.end_at, url=excluded.url, mime=excluded.mime, is_video=excluded.is_video, link=excluded.link,
                   image_url=excluded.image_url, snippet=excluded.snippet",
            )?;
            for l in &s.live {
                ins.execute(params![id, l.guid, l.title, l.status, l.start, l.end, l.url, l.mime, l.is_video as i64, l.link, l.image, l.snippet])?;
            }
        }
        let before: i64 = one(c, "SELECT COALESCE(MAX(id), 0) FROM episodes", [])?.unwrap_or(0);
        {
            let mut ins = c.prepare_cached(
                "INSERT INTO episodes(show_id, guid, title, snippet, description, pub_date, duration, audio_url, mime, is_video, image_url, season,
                   episode_no, chapters_url, chapters_inline, transcripts, season_name, ep_type, alternates, enc_len, soundbites,
                   place, license, social, image_big)
                 VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(show_id, guid) DO UPDATE SET title=excluded.title, snippet=excluded.snippet, description=excluded.description,
                   audio_url=excluded.audio_url, mime=excluded.mime, is_video=excluded.is_video,
                   duration=CASE WHEN excluded.duration>0 THEN excluded.duration ELSE duration END,
                   chapters_url=excluded.chapters_url, chapters_inline=excluded.chapters_inline, transcripts=excluded.transcripts,
                   season=excluded.season, episode_no=excluded.episode_no, season_name=excluded.season_name, ep_type=excluded.ep_type,
                   alternates=excluded.alternates, enc_len=excluded.enc_len, soundbites=excluded.soundbites,
                   place=excluded.place, license=excluded.license, social=excluded.social,
                   image_url=excluded.image_url, image_big=excluded.image_big
                 WHERE title<>excluded.title OR audio_url<>excluded.audio_url OR description<>excluded.description
                   OR chapters_url IS NOT excluded.chapters_url OR chapters_inline IS NOT excluded.chapters_inline
                   OR transcripts IS NOT excluded.transcripts OR season IS NOT excluded.season OR episode_no IS NOT excluded.episode_no
                   OR season_name IS NOT excluded.season_name OR ep_type<>excluded.ep_type OR alternates<>excluded.alternates
                   OR enc_len<>excluded.enc_len OR soundbites<>excluded.soundbites
                   OR place<>excluded.place OR license<>excluded.license OR social<>excluded.social
                   OR image_url IS NOT excluded.image_url OR image_big<>excluded.image_big",
            )?;
            for e in &f.episodes {
                let chapters = if e.chapters.is_empty() { None } else { Some(serde_json::to_string(&e.chapters)?) };
                let trs = if e.transcripts.is_empty() { None } else { Some(serde_json::to_string(&e.transcripts)?) };
                let mime = if e.mime.is_empty() { None } else { Some(&e.mime) };
                let alts = serde_json::to_string(&e.alternates)?;
                let bites = serde_json::to_string(&e.soundbites)?;
                let (place, lic, social) = (opt_json(&e.place)?, opt_json(&e.license)?, serde_json::to_string(&e.social)?);
                ins.execute(params![
                    id, e.guid, e.title, e.snippet, e.description, e.pub_date, e.duration, e.url, mime, e.is_video as i64, e.image, e.season,
                    e.episode_no, e.chapters_url, chapters, trs, e.season_name, e.ep_type, alts, e.len, bites, place, lic, social,
                    e.image_big.clone().unwrap_or_default()
                ])?;
            }
        }
        // People (hosts, guests, ...) of the show and its episodes: replaced as a whole with every change of the feed
        exec(c, "DELETE FROM people WHERE show_id=?", [id])?;
        {
            let mut ins = c.prepare_cached("INSERT INTO people(show_id, episode_id, name, name_key, role, grp, img, href) VALUES(?,?,?,?,?,?,?,?)")?;
            for p in &s.persons {
                ins.execute(params![id, None::<i64>, p.name, p.name.trim().to_lowercase(), p.role, p.group, p.img, p.href])?;
            }
            for e in f.episodes.iter().filter(|e| !e.persons.is_empty()) {
                if let Some(eid) = one::<i64, _>(c, "SELECT id FROM episodes WHERE show_id=? AND guid=?", params![id, e.guid])? {
                    for p in &e.persons {
                        ins.execute(params![id, eid, p.name, p.name.trim().to_lowercase(), p.role, p.group, p.img, p.href])?;
                    }
                }
            }
        }
        // The file to play of every episode with other versions (see alternates.rs)
        crate::alternates::apply(c, crate::alternates::pref(), "e.show_id = ?", &[&id])?;
        let new_ids = db::col::<i64, _>(c, "SELECT id FROM episodes WHERE show_id=? AND id>?", params![id, before])?;
        Ok((id, new_ids))
    })
}

/// Reads a feed text on a blocking thread (parsing large feeds takes a while). prev = fingerprint of the last update.
pub async fn read_text(text: String, prev: Option<String>) -> Result<ReadResult> {
    tokio::task::spawn_blocking(move || feedparse::read_feed_text(&text, prev.as_deref())).await?
}

/// Loads a feed and stores it. subscribe = also subscribe - duplicates are checked first (once before fetching by URL, once after parsing
/// also by title + author). Without subscribe only a preview show is created. Returns { showId, duplicate, title, newIds }.
pub async fn load_feed(core: &Arc<Core>, url: &str, subscribe: bool) -> Result<Value> {
    let mut feed_url = url.trim().to_string();
    // Only web addresses are allowed (a manipulated OPML file could otherwise smuggle in file:// addresses)
    if !is_web(&feed_url) {
        bail!("Invalid feed URL");
    }
    if subscribe {
        let u = feed_url.clone();
        if let Some(d) = core.db.read(move |c| find_subscribed_by_url(c, &u)).await? {
            return Ok(dup_result(d));
        }
    }
    let meta = match fetch_feed(core, &feed_url, None).await {
        Ok(m) => m,
        Err(e) => {
            crate::auth::take_pending(&feed_url); // (a refused login is not kept; the UI asks again)
            return Err(e);
        }
    };
    // A feed that moved for good (permanent redirect) is stored under its new address right away
    if let Some(m) = meta.moved_to.as_ref().filter(|m| is_web(m)) {
        feed_url = m.clone();
    }
    let feed = match read_text(meta.text.clone(), None).await {
        Ok(ReadResult::Feed(f)) => f,
        Ok(ReadResult::Unchanged(_)) => unreachable!(),
        Err(e) => {
            core.remember_unreadable(&feed_url, &meta.text); // (the 'Add feed' window offers to save it)
            return Err(e);
        }
    };
    let (etag, lm) = (meta.etag.clone(), meta.lm.clone());
    let login = crate::auth::take_pending(url).or_else(|| crate::auth::take_pending(&feed_url));
    core.db
        .write(move |c| {
            // (the check and the write happen under the same lock -> no race during a parallel import)
            if subscribe
                && let Some(d) = find_subscribed_by_url(c, &feed_url)?.or(find_subscribed_by_name(c, &feed.show.title, &feed.show.author, -1)?) {
                    return Ok(dup_result(d));
                }
            let (id, new_ids) = apply_feed(c, &feed_url, &feed, etag.as_deref(), lm.as_deref(), subscribe)?;
            exec(c, "UPDATE shows SET feed_hash=? WHERE id=?", params![feed.hash, id])?;
            // the login entered in the 'Add feed' window (see auth.rs) is stored with the show
            if let Some((u, p)) = login {
                crate::auth::save(c, id, &u, &p)?;
            }
            Ok(json!({ "showId": id, "duplicate": false, "title": feed.show.title, "newIds": new_ids }))
        })
        .await
}

/* ---------- Unreachable and moved feeds ---------- */
// Every update of a show is recorded: on success the failure counters are reset, on failure fail_count / first_fail / last_fail /
// last_error / fail_perm are set. fail_perm = 1 if the error points to a feed that is gone for good: HTTP 404 or 410, a domain that does
// not exist any more, or a server that returns something other than a podcast feed.

fn permanent_err(msg: &str) -> bool {
    msg.contains("HTTP 404") || msg.contains("HTTP 410") || msg.contains("NAME_NOT_RESOLVED") || msg.contains("Not a valid podcast feed")
}

/// A show counts as permanently unreachable after at least 3 failed attempts in a row if the failures have lasted 3 days with errors of the
/// permanent kind, or 30 days with any errors (e.g. a server that is switched off and only times out). Such shows are not updated at
/// startup any more and at most once a day; the info window offers to try again or to look for a new address.
pub fn is_dead(s: &Value, now: i64) -> bool {
    let first = db::i(s, "first_fail");
    db::i(s, "fail_count") >= 3 && first > 0 && ((db::i(s, "fail_perm") != 0 && now - first >= 3 * 86_400_000) || now - first >= 30 * 86_400_000)
}

fn record_success(c: &Connection, id: i64) -> Result<()> {
    exec(c, "UPDATE shows SET fail_count=0, first_fail=NULL, last_fail=NULL, last_error=NULL, fail_perm=0 WHERE id=?", [id])?;
    Ok(())
}

fn record_failure(c: &Connection, id: i64, msg: &str) -> Result<()> {
    let now = now_ms();
    let m: String = msg.chars().take(300).collect();
    exec(
        c,
        "UPDATE shows SET fail_count=fail_count+1, first_fail=COALESCE(first_fail, ?), last_fail=?, last_error=?, fail_perm=? WHERE id=?",
        params![now, now, m, permanent_err(&m) as i64, id],
    )?;
    Ok(())
}

/// Moves a show to a new feed address (permanent redirect or <itunes:new-feed-url>). Not done if the address is the same, not a web
/// address, or already used by a subscribed show. A not subscribed preview of the new address is removed - unless it holds data of the user
/// (downloads, playback positions, saved episodes). Returns the new address or None.
fn move_feed_url(c: &Connection, id: i64, from: &str, to: &str) -> Result<Option<String>> {
    let to = to.trim();
    if !is_web(to) || to == from {
        return Ok(None);
    }
    if let Some(o) = row(c, "SELECT id, subscribed FROM shows WHERE feed_url=? AND id<>?", params![to, id])? {
        let oid = db::i(&o, "id");
        let busy: Option<i64> =
            one(c, "SELECT 1 FROM episodes e WHERE show_id=? AND (dl_state IS NOT NULL OR position>0 OR saved=1 OR EXISTS (SELECT 1 FROM bookmarks b WHERE b.episode_id=e.id)) LIMIT 1", [oid])?;
        if db::i(&o, "subscribed") != 0 || busy.is_some() {
            return Ok(None);
        }
        exec(c, "DELETE FROM shows WHERE id=?", [oid])?;
    }
    exec(c, "UPDATE shows SET feed_url=?, etag=NULL, last_modified=NULL WHERE id=?", params![to, id])?;
    Ok(Some(to.to_string()))
}

/// Updates a show. Without `force` the request is conditional (saves data) and an unchanged feed (same fingerprint) is not read again.
/// Returns (new episode ids, whether 'Download new episodes automatically' is on for the show). Success and failure are recorded.
/// A feed that moved for good is followed: a permanent redirect changes the stored address right away; an address announced in
/// <itunes:new-feed-url> is adopted once it has been loaded successfully.
pub async fn refresh_show(core: &Arc<Core>, id: i64, force: bool) -> Result<(Vec<i64>, bool)> {
    let Some(s) = core.db.read(move |c| row(c, "SELECT * FROM shows WHERE id=?", [id])).await? else { return Ok((vec![], false)) };
    let res = refresh_inner(core, id, &s, force).await;
    let db = core.db.clone();
    match res {
        Ok(r) => {
            db.write(move |c| record_success(c, id)).await?;
            Ok(r)
        }
        Err(e) => {
            let msg = e.to_string();
            db.write(move |c| record_failure(c, id, &msg)).await?;
            Err(e)
        }
    }
}

async fn refresh_inner(core: &Arc<Core>, id: i64, s: &Value, force: bool) -> Result<(Vec<i64>, bool)> {
    let old_url = db::s(s, "feed_url").to_string();
    // (a local folder is read again instead, see local.rs)
    if crate::local::is_local(&old_url) {
        return crate::local::refresh(core, &old_url).await;
    }
    let cond = if force { None } else { Some((s.get("etag").and_then(Value::as_str).map(String::from), s.get("last_modified").and_then(Value::as_str).map(String::from))) };
    let meta = fetch_feed(core, &old_url, cond).await?;
    let mut feed_url = old_url.clone();
    if let Some(to) = meta.moved_to.clone() {
        let from = old_url.clone();
        if let Some(n) = core.db.write(move |c| move_feed_url(c, id, &from, &to)).await? {
            feed_url = n;
        }
    }
    // The feed did not change - the server says so (304) or its fingerprint is the same as at the last update: nothing to read or write.
    let prev = if force { None } else { s.get("feed_hash").and_then(Value::as_str).map(String::from) };
    let parsed = if meta.not_modified { None } else { Some(read_text(meta.text.clone(), prev).await?) };
    let feed = match parsed {
        Some(ReadResult::Feed(f)) => f,
        _ => {
            core.db.write(move |c| exec(c, "UPDATE shows SET last_refresh=? WHERE id=?", params![now_ms(), id]).map(|_| ())).await?;
            return Ok((vec![], false));
        }
    };
    let (etag, lm) = (meta.etag.clone(), meta.lm.clone());
    let new_url = feed.show.new_feed_url.clone();
    let fu = feed_url.clone();
    let (_, mut new_ids) = core
        .db
        .write(move |c| {
            let r = apply_feed(c, &fu, &feed, etag.as_deref(), lm.as_deref(), false)?;
            exec(c, "UPDATE shows SET feed_hash=? WHERE id=?", params![feed.hash, id])?;
            Ok(r)
        })
        .await?;
    if let Some(nu) = new_url.filter(|u| is_web(u) && norm_url(u) != norm_url(&feed_url)) {
        // (the announced address may not work yet: then the old one is kept)
        if let Ok(m2) = fetch_feed(core, &nu, None).await
            && let Ok(ReadResult::Feed(f2)) = read_text(m2.text.clone(), None).await {
                let to = m2.moved_to.clone().unwrap_or(nu.clone());
                let from = feed_url.clone();
                let more = core
                    .db
                    .write(move |c| match move_feed_url(c, id, &from, &to)? {
                        Some(moved) => Ok(apply_feed(c, &moved, &f2, m2.etag.as_deref(), m2.lm.as_deref(), false)?.1),
                        None => Ok(vec![]),
                    })
                    .await?;
                new_ids.extend(more);
            }
    }
    let auto = db::i(s, "subscribed") != 0 && db::i(s, "auto_download") != 0;
    Ok((new_ids, auto))
}

/// Discards the manual changes of a show: reloads the feed and takes over its values (if that fails, nothing is changed)
pub async fn reset_info(core: &Arc<Core>, id: i64) -> Result<bool> {
    let Some(url) = core.db.read(move |c| one::<String, _>(c, "SELECT feed_url FROM shows WHERE id=?", [id])).await? else { return Ok(false) };
    if crate::local::is_local(&url) {
        core.db.write(move |c| exec(c, "UPDATE shows SET user_edits=NULL WHERE id=?", [id]).map(|_| ())).await?;
        crate::local::refresh(core, &url).await?;
        return Ok(true);
    }
    let meta = fetch_feed(core, &url, None).await?;
    let ReadResult::Feed(f) = read_text(meta.text.clone(), None).await? else { return Ok(false) };
    core.db
        .write(move |c| {
            exec(c, "UPDATE shows SET user_edits=NULL WHERE id=?", [id])?;
            apply_feed(c, &url, &f, meta.etag.as_deref(), meta.lm.as_deref(), false)?;
            Ok(true)
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalise() {
        assert_eq!(norm_url("https://www.Example.com/feed/"), "example.com/feed");
        assert_eq!(norm_url("http://example.com:8080/a?b=1"), "example.com:8080/a?b=1");
        assert_eq!(norm_url("https://example.com:443/a"), "example.com/a");
    }

    #[test]
    fn charsets() {
        let latin1 = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a>\xfc</a>";
        assert!(decode_feed(latin1, None).contains('ü'));
        let utf8 = "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a>ü</a>";
        assert!(decode_feed(utf8.as_bytes(), Some("text/xml; charset=iso-8859-1")).contains('ü'));
    }
}
