//! OPML import and export of the subscriptions.
//!
//! The import runs in three steps so that the user can choose what to import:
//!   1. 'opml:pick'    - choose the file and read its feed list (no network access yet)
//!   2. 'opml:analyze' - download every feed once to learn its language and categories (progress is reported to the UI);
//!      'opml:retry' repeats this for the feeds that failed (on request of the user)
//!   3. 'opml:run'     - subscribe to the feeds that match the user's selection
//!
//! [`ImportSession`] keeps the state between the steps (one import at a time).
//!
//! Selection filter shared by export and import: null means "everything"; otherwise { langs: [language codes], cats: [category names] }
//! where '' stands for "unknown" (no language / no category). A podcast passes if its language is selected AND at least one of its
//! categories is selected; a podcast without categories counts as category '' (unknown). The UI has the same logic (passesFilter in app.js).

use crate::core::{Core, lock};
use crate::db::{cats_of, rows, s};
use crate::feeds::{fetch_feed, find_subscribed_by_name, find_subscribed_by_url, norm_url, read_text};
use crate::feedparse::ReadResult;
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::Semaphore;

/// At most this many feeds are loaded at the same time, so that big files do not overload the network
const PARALLEL: usize = 6;

/// A feed of the file
#[derive(Clone)]
pub struct Entry {
    pub url: String,
    pub title: String,
}

/// State of an import between its steps
pub struct ImportSession {
    /// Entries in the file
    pub total: usize,
    /// Distinct feed addresses of the file
    pub entries: Vec<Entry>,
    /// Addresses that occur several times in the file (counted as 'already subscribed')
    pub file_dups: usize,
    /// Set when the user aborts; the analysis then stops
    pub cancelled: Arc<AtomicBool>,
    /// Analysed new feeds: { url, title, language, cats }
    pub items: Vec<Value>,
    /// Already subscribed
    pub dup: usize,
    /// Feeds that cannot be loaded: { url, title, error }
    pub failed: Vec<Value>,
    /// Groups of the podcasts in the file (folders / attribute 'category', see groups.rs) by normalised feed address
    pub groups: HashMap<String, Vec<String>>,
}

impl ImportSession {
    /// The answer of 'opml:analyze' / 'opml:retry'
    fn summary(&self) -> Value {
        json!({ "total": self.total, "dup": self.dup, "fail": self.failed.len(), "failed": self.failed, "items": self.items })
    }
}

/// A validated filter: None = everything
pub struct Filter {
    langs: Vec<String>,
    cats: Vec<String>,
}

/// Validates a filter received from the UI: null stays None, otherwise both lists are turned into lists of strings
pub fn normalize_filter(f: &Value) -> Option<Filter> {
    if f.is_null() {
        return None;
    }
    let list = |a: &Value| -> Vec<String> {
        a.as_array().map(|x| x.iter().map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).collect()).unwrap_or_default()
    };
    Some(Filter { langs: list(&f["langs"]), cats: list(&f["cats"]) })
}

/// Does a podcast pass the filter? (see the top of this file)
pub fn passes_filter(language: &str, cats: &[String], f: &Option<Filter>) -> bool {
    let Some(f) = f else { return true };
    if !f.langs.iter().any(|l| l == language) {
        return false;
    }
    if cats.is_empty() {
        return f.cats.iter().any(|c| c.is_empty());
    }
    cats.iter().any(|c| f.cats.contains(c))
}

/// Step 1: reads the feed list of a file and starts a new session. A session that is still around (e.g. its dialog was closed with
/// Escape) is abandoned so that its analysis stops. Returns { total, unique } or { error: true } if the file is not valid OPML.
pub async fn start(core: &Arc<Core>, file: std::path::PathBuf) -> Value {
    if let Some(old) = lock(&core.opml).take() {
        old.cancelled.store(true, Ordering::SeqCst);
    }
    let list = match tokio::fs::read(&file).await {
        Ok(b) => {
            let text = crate::feeds::decode_feed(&b, None);
            tokio::task::spawn_blocking(move || crate::feedparse::parse_outlines(&text)).await.ok().and_then(|r| r.ok())
        }
        Err(_) => None,
    };
    let Some(list) = list else { return json!({ "error": true }) };
    // The same address (after normalisation) several times in the file is only kept once
    let (mut seen, mut entries, mut groups) = (HashSet::new(), vec![], HashMap::new());
    for o in &list {
        let url = s(o, "url").to_string();
        let g = crate::groups::names_of(&o["groups"]);
        if !g.is_empty() {
            groups.entry(norm_url(&url)).or_insert_with(Vec::new).extend(g);
        }
        if seen.insert(norm_url(&url)) {
            entries.push(Entry { url, title: s(o, "title").to_string() });
        }
    }
    let (total, unique) = (list.len(), entries.len());
    *lock(&core.opml) = Some(ImportSession {
        total,
        file_dups: total - unique,
        entries,
        cancelled: Arc::new(AtomicBool::new(false)),
        items: vec![],
        dup: 0,
        failed: vec![],
        groups,
    });
    json!({ "total": total, "unique": unique })
}

/// Result of the analysis of one feed
enum One {
    /// Already subscribed
    Dup,
    /// New: { url, title, language, cats }
    New(Value),
}

/// Step 2 for one feed: loads it and either recognises it as already subscribed or returns its language and categories. Duplicates are
/// detected on three levels so that nothing is subscribed twice: (1) the same address several times in the file is processed only once (see
/// start), (2) feeds whose address is already subscribed are skipped without any download, (3) after parsing, a feed whose title + author
/// match a subscribed show (same podcast under another address) is skipped as well. Errors: (permanent, message) - permanent = a retry is
/// pointless (not a web address).
async fn analyze_one(core: &Arc<Core>, o: &Entry) -> std::result::Result<One, (bool, String)> {
    let url = o.url.trim().to_string();
    if !crate::feeds::is_web(&url) {
        return Err((true, "Invalid feed URL".into()));
    }
    let u2 = url.clone();
    if core.db.read(move |c| find_subscribed_by_url(c, &u2)).await.ok().flatten().is_some() {
        return Ok(One::Dup);
    }
    let f = fetch_feed(core, &url, None).await.map_err(|e| (false, e.to_string()))?;
    let feed = match read_text(f.text, None).await {
        Ok(ReadResult::Feed(feed)) => feed,
        Ok(_) => return Err((false, "Unchanged".into())),
        Err(e) => return Err((false, e.to_string())),
    };
    let (u2, t, a) = (url.clone(), feed.show.title.clone(), feed.show.author.clone());
    let dup = core
        .db
        .read(move |c| Ok(find_subscribed_by_url(c, &u2)?.is_some() || find_subscribed_by_name(c, &t, &a, 0)?.is_some()))
        .await
        .unwrap_or(false);
    if dup {
        return Ok(One::Dup);
    }
    let title = if feed.show.title.is_empty() { o.title.clone() } else { feed.show.title.clone() };
    Ok(One::New(json!({ "url": url, "title": title, "language": feed.show.language, "cats": feed.show.categories })))
}

/// One pass over a list of entries (at most PARALLEL at the same time, progress to the UI). Returns the new feeds, the number of
/// duplicates and the failed entries with (permanent, message).
async fn pass(core: &Arc<Core>, list: Vec<Entry>, retry: bool, cancelled: Arc<AtomicBool>) -> (Vec<Value>, usize, Vec<(Entry, bool, String)>) {
    let sem = Arc::new(Semaphore::new(PARALLEL));
    let done = Arc::new(AtomicUsize::new(0));
    let total = list.len();
    let jobs = list.into_iter().map(|o| {
        let (sem, done, cancelled, core) = (sem.clone(), done.clone(), cancelled.clone(), core.clone());
        async move {
            let _p = sem.acquire().await.ok()?;
            if cancelled.load(Ordering::SeqCst) {
                return None;
            }
            let r = analyze_one(&core, &o).await;
            let n = done.fetch_add(1, Ordering::SeqCst) + 1;
            core.emit("opml:progress", json!({ "done": n, "total": total, "retry": retry }));
            Some((o, r))
        }
    });
    let (mut items, mut dup, mut failed) = (vec![], 0, vec![]);
    for (o, r) in futures_util::future::join_all(jobs).await.into_iter().flatten() {
        match r {
            Ok(One::Dup) => dup += 1,
            Ok(One::New(v)) => items.push(v),
            Err((perm, msg)) => failed.push((o, perm, msg.chars().take(200).collect())),
        }
    }
    (items, dup, failed)
}

/// Step 2 ('opml:analyze', whole = true) or 'Check again' ('opml:retry', whole = false). The whole file starts from empty results (the
/// file's own duplicates already count as 'already subscribed'); feeds that could not be loaded get a second pass (temporary problems such
/// as timeouts, rate limits or a busy server often disappear on a second try); only the ones that fail again are reported. 'Check again'
/// loads the feeds that failed before once more (a single pass per click). Returns { total, dup, fail, failed, items } or
/// { cancelled: true }; null without a session.
pub async fn analyze(core: &Arc<Core>, whole: bool) -> Value {
    let (entries, cancelled) = {
        let mut g = lock(&core.opml);
        let Some(s) = g.as_mut() else { return Value::Null };
        let entries = if whole {
            s.items.clear();
            s.dup = s.file_dups;
            s.entries.clone()
        } else {
            s.failed.iter().map(|f| Entry { url: s_of(f, "url"), title: s_of(f, "title") }).collect()
        };
        (entries, s.cancelled.clone())
    };
    let (mut items, mut dup, failed1) = pass(core, entries, false, cancelled.clone()).await;
    let final_failed: Vec<(Entry, bool, String)> = if whole {
        // Second pass: only the feeds that failed for a reason that might be temporary
        let again: Vec<Entry> = failed1.iter().filter(|f| !f.1).map(|f| f.0.clone()).collect();
        let mut out: Vec<_> = failed1.into_iter().filter(|f| f.1).collect();
        if !again.is_empty() && !cancelled.load(Ordering::SeqCst) {
            let (i2, d2, f2) = pass(core, again, true, cancelled.clone()).await;
            items.extend(i2);
            dup += d2;
            out.extend(f2);
        } else {
            out.extend(again.into_iter().map(|o| (o, false, String::new())));
        }
        out
    } else {
        failed1
    };
    let mut g = lock(&core.opml);
    if cancelled.load(Ordering::SeqCst) {
        if g.as_ref().is_some_and(|s| Arc::ptr_eq(&s.cancelled, &cancelled)) {
            *g = None;
        }
        return json!({ "cancelled": true });
    }
    let Some(s) = g.as_mut() else { return json!({ "cancelled": true }) };
    s.items.extend(items);
    s.dup += dup;
    // error = reason of the last failed attempt (shown next to the name in the selection dialog)
    s.failed = final_failed
        .into_iter()
        .map(|(o, _, e)| json!({ "url": o.url, "title": if o.title.is_empty() { o.url.clone() } else { o.title.clone() }, "error": e }))
        .collect();
    s.summary()
}

fn s_of(v: &Value, k: &str) -> String {
    s(v, k).to_string()
}

/// Aborts the import (while analysing or when the selection dialog is closed)
pub fn cancel(core: &Arc<Core>) {
    if let Some(s) = lock(&core.opml).take() {
        s.cancelled.store(true, Ordering::SeqCst);
    }
}

/// Step 3: subscribes to the analysed feeds that match the filter (null = all) and - if given - are among the feed addresses `urls` the
/// user left checked in the list of new podcasts. The feeds are downloaded again here instead of keeping every parsed feed in memory after
/// the analysis (big files would need a lot of memory); load_feed repeats the duplicate check right before subscribing. A feed that fails
/// here gets one more try. Returns the counters for the result message.
pub async fn run(core: &Arc<Core>, filter: &Value, urls: &Value) -> Value {
    let Some(s) = lock(&core.opml).take() else { return Value::Null };
    let f = normalize_filter(filter);
    let picked: Option<HashSet<String>> = urls.as_array().map(|a| a.iter().filter_map(|u| u.as_str().map(String::from)).collect());
    let chosen: Vec<Value> = s
        .items
        .iter()
        .filter(|i| {
            let cats: Vec<String> = i["cats"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect()).unwrap_or_default();
            passes_filter(crate::db::s(i, "language"), &cats, &f) && picked.as_ref().is_none_or(|p| p.contains(crate::db::s(i, "url")))
        })
        .cloned()
        .collect();
    let total = chosen.len();
    let sem = Arc::new(Semaphore::new(PARALLEL));
    let done = Arc::new(AtomicUsize::new(0));
    let groups = Arc::new(s.groups.clone());
    let jobs = chosen.into_iter().map(|i| {
        let (sem, done, core, groups) = (sem.clone(), done.clone(), core.clone(), groups.clone());
        async move {
            let _p = sem.acquire().await.ok();
            let url = crate::db::s(&i, "url").to_string();
            let mut res = None;
            for _ in 0..2 {
                if let Ok(r) = crate::feeds::load_feed(&core, &url, true).await {
                    res = Some(r["duplicate"] == Value::Bool(true));
                    // (a newly subscribed podcast gets its groups of the file; an already subscribed one keeps its own)
                    if res == Some(false)
                        && let (Some(id), Some(g)) = (r["showId"].as_i64(), groups.get(&norm_url(&url)).cloned())
                    {
                        let _ = core.db.write(move |c| crate::groups::set(c, id, &g)).await;
                    }
                    break;
                }
            }
            core.emit("opml:progress", json!({ "done": done.fetch_add(1, Ordering::SeqCst) + 1, "total": total, "run": true }));
            res
        }
    });
    let (mut ok, mut dup, mut fail) = (0, s.dup, s.failed.len());
    for r in futures_util::future::join_all(jobs).await {
        match r {
            Some(true) => dup += 1,
            Some(false) => ok += 1,
            None => fail += 1,
        }
    }
    core.data_changed("feeds");
    json!({ "ok": ok, "dup": dup, "fail": fail, "skipped": s.items.len() - total, "total": s.total })
}

/// The subscribed shows that match the export filter, sorted by title: (title, feed address, groups)
pub async fn exportable(core: &Arc<Core>, filter: &Value) -> Result<Vec<(String, String, Vec<String>)>> {
    let f = normalize_filter(filter);
    let list = core.db.read(|c| rows(c, "SELECT title, feed_url, language, cats, groups FROM shows WHERE subscribed=1 AND feed_url NOT LIKE 'local:%' ORDER BY title COLLATE NOCASE", [])).await?;
    Ok(list
        .iter()
        .filter(|r| passes_filter(s(r, "language"), &cats_of(s(r, "cats")), &f))
        .map(|r| (s(r, "title").to_string(), s(r, "feed_url").to_string(), crate::groups::parse(s(r, "groups"))))
        .collect())
}

/// OPML text of a list of shows; the groups go into the attribute 'category' as "/Name,/Other" (OPML 2.0; names have no ',' or '/')
pub fn opml_text(list: &[(String, String, Vec<String>)]) -> String {
    use crate::util::xml_escape as esc;
    let lines: Vec<String> = list
        .iter()
        .map(|(t, u, g)| {
            let cat = if g.is_empty() { String::new() } else { format!(" category=\"{}\"", esc(&g.iter().map(|x| format!("/{x}")).collect::<Vec<_>>().join(","))) };
            format!("    <outline type=\"rss\" text=\"{}\" title=\"{}\" xmlUrl=\"{}\"{cat}/>", esc(t), esc(t), esc(u))
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<opml version=\"2.0\">\n  <head><title>AUTEVICO Mediaverse Podcasts subscriptions</title></head>\n  <body>\n{}\n  </body>\n</opml>\n",
        lines.join("\n")
    )
}

/// Export: writes the subscriptions that match the filter (null = all) to an OPML file chosen by the user. Returns the number of exported
/// podcasts, 0 if nothing matched, null if the save dialog was cancelled.
pub async fn export(core: &Arc<Core>, filter: &Value) -> Result<Value> {
    let list = exportable(core, filter).await?;
    if list.is_empty() {
        return Ok(json!(0));
    }
    let data = opml_text(&list).into_bytes();
    match crate::platform::save_bytes(core, "", None, "Podcasts-subscriptions.opml", ("OPML", &["opml"]), data, None).await? {
        Some(_) => Ok(json!(list.len())),
        None => Ok(Value::Null),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter() {
        let f = normalize_filter(&json!({ "langs": ["de", ""], "cats": ["News", ""] }));
        assert!(passes_filter("de", &["News".into()], &f));
        assert!(!passes_filter("en", &["News".into()], &f));
        assert!(passes_filter("", &[], &f));
        assert!(!passes_filter("de", &["Comedy".into()], &f));
        assert!(passes_filter("xx", &[], &None));
    }

    #[test]
    fn text() {
        let t = opml_text(&[("A & B".into(), "https://x/feed?a=1&b=2".into(), vec!["News".into(), "Kids & Family".into()])]);
        assert!(t.contains("text=\"A &amp; B\""));
        assert!(t.contains("xmlUrl=\"https://x/feed?a=1&amp;b=2\""));
        assert!(t.contains("category=\"/News,/Kids &amp; Family\""));
        let back = crate::feedparse::parse_outlines(&t).unwrap();
        assert_eq!(back[0]["url"], "https://x/feed?a=1&b=2");
        assert_eq!(back[0]["groups"], json!(["News", "Kids & Family"]));
        // groups from folders (the innermost folder counts) and from 'category'
        let f = r#"<opml version="2.0"><body><outline text="Science"><outline text="Space"><outline xmlUrl="https://a/f" category="/x/Daily"/></outline>
            <outline xmlUrl="https://b/f"/></outline><outline xmlUrl="https://c/f"/></body></opml>"#;
        let back = crate::feedparse::parse_outlines(f).unwrap();
        assert_eq!(back.iter().map(|o| o["groups"].clone()).collect::<Vec<_>>(), vec![json!(["Space", "Daily"]), json!(["Science"]), json!([])]);
    }
}
