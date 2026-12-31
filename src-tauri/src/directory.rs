//! Podcast directories: the Apple directory (iTunes Search API, top charts) and Podcast Index (podcastindex.org).
//!
//! Both deliver results in the same internal format { id, title, author, image, feedUrl, genreIds, episodes, released } (genreIds =
//! categories as genre ids of the Apple directory including sub categories, episodes = number of episodes, released = date of the newest
//! episode in ms). Which directories are used is chosen in the settings (dirSource: 'both', 'apple', 'pi'); Podcast Index is only
//! available if the program has its API key.
//!
//! Podcast Index: every request is signed with the API key of the program: the headers X-Auth-Key, X-Auth-Date (Unix time) and
//! Authorization = SHA-1 of key + secret + time. The key is built into the program at compile time from pikey.json, which the build
//! workflow writes from the repository secrets PODCASTINDEX_API_KEY / PODCASTINDEX_API_SECRET (the file is not in the repository), or is
//! read at run time from the environment variables of the same names (development). Without a key the source is not available.

use crate::core::{Core, lock, now_ms};
use crate::db::{col, rows};
use crate::feeds::norm_url;
use crate::util::get_json;
use anyhow::{Result, anyhow};
use futures_util::future::join_all;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::Semaphore;

/// Top-level podcast categories (genre ids of the Apple directory) that the charts can be restricted to, with their English names (the
/// categories of feeds are these names; Podcast Index categories are matched by name or by one of the parts: 'Society & Culture' ->
/// 'Society', 'Culture')
pub const GENRES: [(i64, &str); 19] = [
    (1301, "Arts"),
    (1321, "Business"),
    (1303, "Comedy"),
    (1304, "Education"),
    (1483, "Fiction"),
    (1511, "Government"),
    (1487, "History"),
    (1512, "Health & Fitness"),
    (1305, "Kids & Family"),
    (1502, "Leisure"),
    (1310, "Music"),
    (1489, "News"),
    (1314, "Religion & Spirituality"),
    (1533, "Science"),
    (1324, "Society & Culture"),
    (1545, "Sports"),
    (1318, "Technology"),
    (1488, "True Crime"),
    (1309, "TV & Film"),
];

/// Genre id of a category name (Apple category of a feed)
pub fn genre_of(cat: &str) -> Option<i64> {
    GENRES.iter().find(|(_, n)| *n == cat).map(|(id, _)| *id)
}

/// Genre id of a Podcast Index category (whole name or one of its parts, case-insensitive)
fn genre_by_pi_name(cat: &str) -> Option<i64> {
    let c = cat.to_lowercase();
    GENRES.iter().find(|(_, n)| n.to_lowercase() == c || n.split(" & ").any(|p| p.to_lowercase() == c)).map(|(id, _)| *id)
}

/// Language of the podcasts of a country (Podcast Index filters its trending list by language, not by country; the charts of 'all
/// countries' with a language use the Apple storefronts of that language)
pub const LANG_OF: [(&str, &str); 43] = [
    ("de", "de"), ("at", "de"), ("ch", "de"), ("us", "en"), ("gb", "en"), ("ie", "en"), ("ca", "en"), ("au", "en"), ("nz", "en"),
    ("in", "en"), ("za", "en"), ("sg", "en"), ("ph", "en"), ("fr", "fr"), ("be", "fr"), ("lu", "fr"), ("it", "it"), ("es", "es"),
    ("mx", "es"), ("ar", "es"), ("cl", "es"), ("co", "es"), ("pt", "pt"), ("br", "pt"), ("nl", "nl"), ("dk", "da"), ("se", "sv"),
    ("no", "no"), ("fi", "fi"), ("pl", "pl"), ("cz", "cs"), ("sk", "sk"), ("hu", "hu"), ("gr", "el"), ("tr", "tr"), ("ro", "ro"), ("jp", "ja"),
    ("kr", "ko"), ("il", "he"), ("ae", "ar"), ("id", "id"), ("ru", "ru"), ("ua", "uk"),
];

fn lang_of(country: &str) -> Option<&'static str> {
    LANG_OF.iter().find(|(c, _)| *c == country).map(|(_, l)| *l)
}

/// Apple has no list across all countries: for 'all countries' the directories of these large storefronts are asked and merged
const ALL_STORES: [&str; 8] = ["us", "gb", "de", "fr", "es", "it", "br", "jp"];

const PI_API: &str = "https://api.podcastindex.org/api/1.0";

/// Key of Podcast Index built into the program (see the top of this file); None in builds without the secrets
fn built_in_key() -> Option<(String, String)> {
    let j: Value = serde_json::from_str(option_env!("PODCASTS_PIKEY").unwrap_or("")).ok()?;
    let (k, s) = (j["key"].as_str()?, j["secret"].as_str()?);
    (!k.is_empty() && !s.is_empty()).then(|| (k.to_string(), s.to_string()))
}

/// Key and secret of Podcast Index: the built-in key, otherwise the environment variables
fn pi_key() -> Option<(String, String)> {
    built_in_key().or_else(|| {
        let env = |a: &str, b: &str| std::env::var(a).or_else(|_| std::env::var(b)).ok().filter(|v| !v.is_empty());
        Some((env("PODCASTINDEX_API_KEY", "PODCASTINDEX_KEY")?, env("PODCASTINDEX_API_SECRET", "PODCASTINDEX_SECRET")?))
    })
}

/// true if Podcast Index can be used (the program has a key)
pub fn pi_available() -> bool {
    pi_key().is_some()
}

/// A cached answer: time and value
type Cached = (i64, Value);
/// Answers are cached for one hour (the directories change slowly and answer too many requests in a short time with errors)
const CACHE_MS: i64 = 3_600_000;

/// State of the directories: caches and the limit of parallel requests to the iTunes Search API
pub struct Directory {
    /// Charts per 'country|genre'
    top: std::sync::Mutex<HashMap<String, Cached>>,
    /// Search results per 'country|field|term'
    search: std::sync::Mutex<HashMap<String, Cached>>,
    /// Podcast Index answers per address
    pi: std::sync::Mutex<HashMap<String, Cached>>,
    /// At most two requests to the Search API at the same time
    itunes: Semaphore,
}

impl Directory {
    pub fn new() -> Self {
        Directory { top: Default::default(), search: Default::default(), pi: Default::default(), itunes: Semaphore::new(2) }
    }
}

impl Default for Directory {
    fn default() -> Self {
        Self::new()
    }
}

/// Value from a cache if it is younger than an hour
fn cached(m: &std::sync::Mutex<HashMap<String, Cached>>, k: &str) -> Option<Value> {
    lock(m).get(k).filter(|(t, _)| now_ms() - t < CACHE_MS).map(|(_, v)| v.clone())
}
/// Stores a value in a cache (a cache that grew too big is emptied first)
fn store(m: &std::sync::Mutex<HashMap<String, Cached>>, k: String, v: &Value, max: usize) {
    let mut c = lock(m);
    if c.len() > max {
        c.clear();
    }
    c.insert(k, (now_ms(), v.clone()));
}

/// Converts an iTunes record into the internal format
fn map_itunes(r: &Value) -> Value {
    let released = r["releaseDate"].as_str().and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok()).map(|d| d.timestamp_millis()).unwrap_or(0);
    let genre_ids: Vec<i64> =
        r["genreIds"].as_array().map(|a| a.iter().filter_map(|g| g.as_str().and_then(|s| s.parse().ok()).or_else(|| g.as_i64())).collect()).unwrap_or_default();
    json!({
        "id": r["collectionId"], "title": r["collectionName"].as_str().or(r["trackName"].as_str()).unwrap_or(""),
        "author": r["artistName"].as_str().unwrap_or(""), "image": r["artworkUrl600"].as_str().or(r["artworkUrl100"].as_str()),
        "feedUrl": r["feedUrl"], "genreIds": genre_ids, "episodes": r["trackCount"].as_i64().unwrap_or(0), "released": released,
    })
}

/// Validates a country code received from the UI (two letters), otherwise the system country is used
pub fn valid_country(core: &Core, c: &str) -> String {
    if c.len() == 2 && c.bytes().all(|b| b.is_ascii_alphabetic()) { c.to_lowercase() } else { core.country() }
}

/// Top 200 podcasts of a country (optionally of one category) from the Apple directory; feed addresses and details are resolved by
/// iTunes lookup (100 ids per request). The order of the chart is kept.
async fn top_charts(core: &Arc<Core>, c: &str, genre: i64) -> Result<Vec<Value>> {
    let key = format!("{c}|{genre}");
    if let Some(v) = cached(&core.directory.top, &key) {
        return Ok(serde_json::from_value(v)?);
    }
    let g = if genre != 0 { format!("/genre={genre}") } else { String::new() };
    let a = get_json(core, &format!("https://itunes.apple.com/{c}/rss/toppodcasts/limit=200{g}/json"), &[], 20).await?;
    let entries = match &a["feed"]["entry"] {
        Value::Array(x) => x.clone(),
        Value::Null => vec![],
        one => vec![one.clone()],
    };
    let ids: Vec<String> = entries.iter().filter_map(|e| e["id"]["attributes"]["im:id"].as_str().map(String::from)).collect();
    let lookups = ids.chunks(100).map(|ch| {
        let url = format!("https://itunes.apple.com/lookup?id={}&country={c}", ch.join(","));
        async move { get_json(core, &url, &[], 20).await }
    });
    let mut by_id = HashMap::new();
    for r in join_all(lookups).await {
        for x in r?["results"].as_array().cloned().unwrap_or_default() {
            by_id.insert(x["collectionId"].to_string(), x);
        }
    }
    let v: Vec<Value> = ids.iter().filter_map(|i| by_id.get(i)).filter(|r| r["feedUrl"].is_string()).map(map_itunes).collect();
    store(&core.directory.top, key, &json!(v), 400);
    Ok(v)
}

/// One request to Podcast Index (signed, with cache)
pub(crate) async fn pi_get(core: &Arc<Core>, endpoint: &str, params: &[(&str, String)]) -> Result<Value> {
    let (key, secret) = pi_key().ok_or_else(|| anyhow!("Podcast Index not available"))?;
    let q = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(params.iter().map(|(k, v)| (*k, v.as_str()))).finish();
    let url = format!("{PI_API}{endpoint}?{q}");
    if let Some(v) = cached(&core.directory.pi, &url) {
        return Ok(v);
    }
    let date = (now_ms() / 1000).to_string();
    let auth = hex::encode(Sha1::digest(format!("{key}{secret}{date}").as_bytes()));
    let v = get_json(core, &url, &[("X-Auth-Key", key), ("X-Auth-Date", date), ("Authorization", auth)], 20).await?;
    store(&core.directory.pi, url, &v, 200);
    Ok(v)
}

/// Podcast Index feed -> internal format (id with the prefix 'pi:'; itunesId for recognising the same podcast in the Apple results)
pub(crate) fn map_pi(f: &Value) -> Value {
    let mut genres: Vec<i64> = vec![];
    if let Some(m) = f["categories"].as_object() {
        for c in m.values().filter_map(Value::as_str) {
            if let Some(g) = genre_by_pi_name(c)
                && !genres.contains(&g)
            {
                genres.push(g);
            }
        }
    }
    let t = [&f["newestItemPublishTime"], &f["newestItemPubdate"], &f["lastUpdateTime"]].iter().find_map(|x| x.as_i64().filter(|v| *v > 0)).unwrap_or(0);
    let author = f["author"].as_str().filter(|s| !s.trim().is_empty()).or(f["ownerName"].as_str()).unwrap_or("").trim().to_string();
    let image = f["artwork"].as_str().filter(|s| !s.is_empty()).or(f["image"].as_str()).filter(|s| !s.is_empty());
    json!({
        "id": format!("pi:{}", f["id"]), "title": f["title"].as_str().unwrap_or("").trim(), "author": author, "image": image,
        "feedUrl": f["url"], "genreIds": genres, "episodes": f["episodeCount"].as_i64().unwrap_or(0), "released": t * 1000,
        "itunesId": f["itunesId"].as_i64().filter(|v| *v > 0), "source": "pi",
    })
}

/// Feeds of Podcast Index that can be used: a web address and not marked as dead
fn pi_feeds(j: &Value) -> Vec<Value> {
    j["feeds"]
        .as_array()
        .map(|a| a.iter().filter(|f| crate::feeds::is_web(f["url"].as_str().unwrap_or("")) && !crate::util::truthy(&f["dead"])).map(map_pi).collect())
        .unwrap_or_default()
}

/// Episodes with a person in all podcasts (since 3.5.5): the search of Podcast Index by person (the persons of Podcasting 2.0 and names in
/// the texts of the episodes), newest first, at most 60, as [{ title, date (ms), duration, image, feedUrl, feedTitle, guid, subscribed }].
/// Only on a click on the page of the person - the name goes to Podcast Index, nothing else.
pub async fn by_person(core: &Arc<Core>, name: &str) -> Result<Vec<Value>> {
    let name = name.trim();
    if name.chars().count() < 3 {
        return Ok(vec![]);
    }
    let j = pi_get(core, "/search/byperson", &[("q", name.to_string()), ("max", "60".into())]).await?;
    let subs: std::collections::HashSet<String> = core
        .db
        .read(|c| {
            let mut st = c.prepare("SELECT feed_url FROM shows WHERE subscribed=1")?;
            let v = st.query_map([], |r| r.get::<_, String>(0))?.filter_map(|x| x.ok()).map(|u| crate::feeds::norm_url(&u)).collect();
            Ok(v)
        })
        .await
        .unwrap_or_default();
    let mut out: Vec<Value> = j["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|it| crate::feeds::is_web(it["feedUrl"].as_str().unwrap_or("")))
        .map(|it| {
            let feed = it["feedUrl"].as_str().unwrap_or("");
            let image = [&it["image"], &it["feedImage"]].iter().find_map(|x| x.as_str().filter(|s| !s.is_empty())).map(String::from);
            json!({
                "title": it["title"].as_str().unwrap_or("").trim(), "date": it["datePublished"].as_i64().unwrap_or(0) * 1000,
                "duration": it["duration"].as_i64().unwrap_or(0), "image": image, "feedUrl": feed,
                "feedTitle": it["feedTitle"].as_str().unwrap_or("").trim(), "guid": it["guid"], "subscribed": subs.contains(&crate::feeds::norm_url(feed)),
            })
        })
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(v["date"].as_i64().unwrap_or(0)));
    out.dedup_by(|a, b| a["feedUrl"] == b["feedUrl"] && a["title"] == b["title"]);
    Ok(out)
}

/// Search in Podcast Index (podcast names and publishers; it cannot search descriptions or episode titles)
async fn pi_search(core: &Arc<Core>, term: &str) -> Result<Vec<Value>> {
    Ok(pi_feeds(&pi_get(core, "/search/byterm", &[("q", term.to_string()), ("max", "200".into())]).await?))
}

/// Trending podcasts of Podcast Index in the language of a country, optionally of one category. country 'all' = worldwide, optionally only
/// the language `lang` (with its regional variants, e.g. de, de-de, de-at, de-ch - feeds give both forms).
async fn pi_trending(core: &Arc<Core>, country: &str, genre: i64, lang: &str) -> Result<Vec<Value>> {
    let mut p = vec![("max", "200".to_string())];
    if country != "all" {
        let l = lang_of(country).unwrap_or("en");
        p.push(("lang", format!("{l},{l}-{country}")));
    } else if !lang.is_empty() {
        let mut v = vec![lang.to_string()];
        v.extend(LANG_OF.iter().filter(|(_, l)| *l == lang).map(|(c, _)| format!("{lang}-{c}")));
        p.push(("lang", v.join(",")));
    }
    if let Some((_, name)) = GENRES.iter().find(|(id, _)| *id == genre) {
        p.push(("cat", name.split(" & ").collect::<Vec<_>>().join(",")));
    }
    Ok(pi_feeds(&pi_get(core, "/podcasts/trending", &p).await?))
}

/// A source of results (one directory request) for from_sources
type Job<'a> = Pin<Box<dyn Future<Output = Result<Vec<Value>>> + Send + 'a>>;

/// Merges the result lists of several sources: alternately one entry of each list (the order of each list is kept), the same podcast only
/// once (same feed address or the same Apple id). Fails only if every source failed. At most 1000 results.
async fn from_sources(jobs: Vec<Job<'_>>) -> Result<Vec<Value>> {
    if jobs.is_empty() {
        return Ok(vec![]);
    }
    let settled = join_all(jobs).await;
    if settled.iter().all(|r| r.is_err()) {
        return Err(settled.into_iter().find_map(|r| r.err()).unwrap_or_else(|| anyhow!("Directory unavailable")));
    }
    let lists: Vec<Vec<Value>> = settled.into_iter().map(|r| r.unwrap_or_default()).collect();
    let (mut seen_url, mut seen_id, mut out) = (HashSet::new(), HashSet::new(), vec![]);
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..longest {
        for l in &lists {
            let Some(r) = l.get(i) else { continue };
            let Some(fu) = r["feedUrl"].as_str() else { continue };
            let k = norm_url(fu);
            let aid = match (&r["itunesId"], r["source"].as_str()) {
                (Value::Number(n), _) => n.to_string(),
                (_, Some("pi")) => String::new(),
                _ => match &r["id"] {
                    Value::Number(n) => n.to_string(),
                    Value::String(s) => s.clone(),
                    _ => String::new(),
                },
            };
            if seen_url.contains(&k) || (!aid.is_empty() && seen_id.contains(&aid)) {
                continue;
            }
            seen_url.insert(k);
            if !aid.is_empty() {
                seen_id.insert(aid);
            }
            out.push(r.clone());
        }
    }
    out.truncate(1000);
    Ok(out)
}

/// Whether the Apple directory / Podcast Index are used (setting dirSource; Podcast Index only with a key)
fn use_apple(core: &Core) -> bool {
    core.set().s("dirSource") != "pi" || !pi_available()
}
fn use_pi(core: &Core) -> bool {
    core.set().s("dirSource") != "apple" && pi_available()
}

/// Charts of a country (genre 0 = all categories): Apple top charts and/or the trending podcasts of Podcast Index. c = 'all': Apple has no
/// charts across countries, so the charts of several storefronts are merged (ALL_STORES, or with a language the storefronts of that
/// language); Podcast Index gives its worldwide trending podcasts (optionally of the language).
pub async fn charts(core: &Arc<Core>, c: &str, genre: i64, lang: &str) -> Result<Vec<Value>> {
    let mut jobs: Vec<Job> = vec![];
    if use_apple(core) {
        let c2 = c.to_string();
        let lang2 = lang.to_string();
        jobs.push(Box::pin(async move {
            if c2 == "all" {
                let stores: Vec<&str> =
                    if lang2.is_empty() { ALL_STORES.to_vec() } else { LANG_OF.iter().filter(|(_, l)| *l == lang2).map(|(c, _)| *c).collect() };
                from_sources(stores.into_iter().map(|s| Box::pin(top_charts(core, s, genre)) as Job).collect()).await
            } else {
                top_charts(core, &c2, genre).await
            }
        }));
    }
    if use_pi(core) {
        jobs.push(Box::pin(pi_trending(core, c, genre, lang)));
    }
    from_sources(jobs).await
}

/// One request to the iTunes Search API (with cache). field = 'name' | 'desc' | 'eps'. If Apple rejects the attribute, the request is
/// repeated without it (then the term is searched in all fields of the entity).
async fn itunes_search(core: &Arc<Core>, term: &str, c: &str, field: &str) -> Result<Vec<Value>> {
    let key = format!("{c}|{field}|{}", term.to_lowercase());
    if let Some(v) = cached(&core.directory.search, &key) {
        return Ok(serde_json::from_value(v)?);
    }
    let enc = percent_encoding::utf8_percent_encode(term, percent_encoding::NON_ALPHANUMERIC);
    let entity = if field == "eps" { "podcastEpisode" } else { "podcast" };
    let base = format!("https://itunes.apple.com/search?media=podcast&limit=200&country={c}&term={enc}&entity={entity}");
    let attr = if field == "desc" { "descriptionTerm" } else { "titleTerm" };
    let r = {
        let _p = core.directory.itunes.acquire().await?;
        match get_json(core, &format!("{base}&attribute={attr}"), &[], 20).await {
            Err(e) if e.to_string() == "HTTP 400" => get_json(core, &base, &[], 20).await,
            x => x,
        }
    }
    .map_err(|_| anyhow!("Search unavailable"))?;
    let v: Vec<Value> = r["results"].as_array().map(|a| a.iter().filter(|x| x["feedUrl"].is_string()).cloned().collect()).unwrap_or_default();
    store(&core.directory.search, key, &json!(v), 300);
    Ok(v)
}

/// Turns episode hits into podcast records: the full podcast data is looked up by id (100 ids per request); if the lookup fails, the data
/// contained in the episode hit is used.
async fn podcasts_of_episodes(core: &Arc<Core>, eps: Vec<Value>, c: &str) -> Vec<Value> {
    let mut ids: Vec<i64> = vec![];
    for e in &eps {
        if let Some(id) = e["collectionId"].as_i64()
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    }
    let mut by_id: HashMap<i64, Value> = HashMap::new();
    for ch in ids.chunks(100) {
        let list = ch.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
        let Ok(_p) = core.directory.itunes.acquire().await else { break };
        if let Ok(r) = get_json(core, &format!("https://itunes.apple.com/lookup?id={list}&country={c}"), &[], 20).await {
            for x in r["results"].as_array().cloned().unwrap_or_default() {
                if let Some(id) = x["collectionId"].as_i64() {
                    by_id.insert(id, x);
                }
            }
        }
    }
    ids.iter()
        .map(|id| match by_id.get(id) {
            Some(full) if full["feedUrl"].is_string() => full.clone(),
            _ => {
                let e = eps.iter().find(|x| x["collectionId"].as_i64() == Some(*id)).cloned().unwrap_or(Value::Null);
                let genres: Vec<Value> = e["genres"].as_array().map(|a| a.iter().filter_map(|g| g.get("id").cloned()).collect()).unwrap_or_default();
                json!({ "collectionId": id, "collectionName": e["collectionName"], "artistName": e["artistName"].as_str().unwrap_or(""),
                    "artworkUrl600": e["artworkUrl600"].as_str().or(e["artworkUrl160"].as_str()), "feedUrl": e["feedUrl"],
                    "genreIds": genres, "trackCount": 0, "releaseDate": e["releaseDate"] })
            }
        })
        .collect()
}

/// The whole search in the Apple directory: one request per field and storefront; the results are merged in the order podcast name,
/// description, episode titles (and within each field the user's country first), duplicates (same feed address) are dropped. At most
/// 1000 results. Fails only if every request failed. fields = { name, eps, desc } (missing = searched).
async fn apple_search(core: &Arc<Core>, term: &str, country: &str, fields: &Value) -> Result<Vec<Value>> {
    let chosen: Vec<&str> = ["name", "desc", "eps"].into_iter().filter(|k| fields[*k] != json!(false)).collect();
    if chosen.is_empty() || term.is_empty() {
        return Ok(vec![]);
    }
    let stores: Vec<String> = if country == "all" {
        let mut v = vec![core.country()];
        for s in ALL_STORES {
            if !v.iter().any(|x| x == s) {
                v.push(s.into());
            }
        }
        v
    } else {
        vec![valid_country(core, country)]
    };
    let mut jobs = vec![];
    for f in &chosen {
        for c in &stores {
            let (f, c) = (f.to_string(), c.clone());
            jobs.push(async move {
                let res = itunes_search(core, term, &c, &f).await?;
                Ok::<_, anyhow::Error>(if f == "eps" { podcasts_of_episodes(core, res, &c).await } else { res })
            });
        }
    }
    let settled = join_all(jobs).await;
    if settled.iter().all(|r| r.is_err()) {
        return Err(anyhow!("Search unavailable"));
    }
    let (mut seen, mut out) = (HashSet::new(), vec![]);
    for r in settled.into_iter().flatten() {
        for x in r {
            let Some(fu) = x["feedUrl"].as_str() else { continue };
            if seen.insert(norm_url(fu)) {
                out.push(map_itunes(&x));
                if out.len() >= 1000 {
                    return Ok(out);
                }
            }
        }
    }
    Ok(out)
}

/// Search: Apple (fields as chosen) and/or Podcast Index (podcast names and publishers - only if the name field is searched)
pub async fn search(core: &Arc<Core>, term: &str, country: &str, fields: &Value) -> Result<Vec<Value>> {
    let mut jobs: Vec<Job> = vec![];
    if use_apple(core) {
        jobs.push(Box::pin(apple_search(core, term, country, fields)));
    }
    if use_pi(core) && fields["name"] != json!(false) {
        jobs.push(Box::pin(pi_search(core, term)));
    }
    from_sources(jobs).await
}

/// Prepares a result list for the UI: removes the podcasts the user does not want to be suggested any more, adds the rank (position in the
/// list) and showId = id of the subscribed show with the same feed address (null if not subscribed)
pub async fn visible_results(core: &Arc<Core>, list: Vec<Value>) -> Result<Vec<Value>> {
    let (blocked, subs) = core
        .db
        .read(|c| {
            let blocked: HashSet<String> = col::<String, _>(c, "SELECT feed_url_norm FROM discover_blocked", [])?.into_iter().collect();
            let subs: HashMap<String, i64> = rows(c, "SELECT id, feed_url FROM shows WHERE subscribed=1", [])?
                .iter()
                .map(|s| (norm_url(crate::db::s(s, "feed_url")), crate::db::i(s, "id")))
                .collect();
            Ok((blocked, subs))
        })
        .await?;
    Ok(list
        .into_iter()
        .filter(|r| !blocked.contains(&norm_url(r["feedUrl"].as_str().unwrap_or(""))))
        .enumerate()
        .map(|(i, mut r)| {
            let k = norm_url(r["feedUrl"].as_str().unwrap_or(""));
            r["rank"] = json!(i);
            r["showId"] = json!(subs.get(&k));
            r
        })
        .collect())
}

/// Number of podcasts per section of the external recommendations
const EXT_ROW: usize = 15;

/// Recommendations of podcasts that are not subscribed (view 'Recommendations', setting recExternal), from the charts of the system country:
/// 'Popular in <category>' for the categories the user listens to most (listening of the last 90 days; without a history the categories of
/// the subscriptions; at most 2), then 'Popular podcasts' (all categories). Subscribed podcasts, excluded podcasts and podcasts already shown
/// in an earlier section are left out. Returns [] when offline.
pub async fn external_recommendations(core: &Arc<Core>) -> Result<Vec<Value>> {
    let since = crate::util::day_before(90);
    let (listened, subs) = core
        .db
        .read(move |c| {
            Ok((
                rows(c, "SELECT s.cats, SUM(l.seconds) AS secs FROM listen_log l JOIN shows s ON s.id = l.show_id WHERE l.day >= ? GROUP BY l.show_id", [since])?,
                rows(c, "SELECT cats FROM shows WHERE subscribed=1", [])?,
            ))
        })
        .await?;
    let mut score: HashMap<String, f64> = HashMap::new();
    // (adds the weight to every directory genre among the categories of a podcast)
    let add = |score: &mut HashMap<String, f64>, cats: &str, w: f64| {
        for c in crate::db::cats_of(cats) {
            if genre_of(&c).is_some() {
                *score.entry(c).or_default() += w;
            }
        }
    };
    for r in &listened {
        add(&mut score, crate::db::s(r, "cats"), r["secs"].as_f64().unwrap_or(0.0));
    }
    if score.is_empty() {
        for r in &subs {
            add(&mut score, crate::db::s(r, "cats"), 1.0);
        }
    }
    let mut top: Vec<(String, f64)> = score.into_iter().collect();
    top.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
    let c = core.country();
    let mut shown: HashSet<String> = HashSet::new();
    let mut out = vec![];
    let mut sections: Vec<(Option<i64>, &str)> = top.iter().take(2).filter_map(|(cat, _)| genre_of(cat)).map(|g| (Some(g), "extCat")).collect();
    sections.push((None, "extTop"));
    for (genre, key) in sections {
        let Ok(list) = charts(core, &c, genre.unwrap_or(0), "").await else { continue };
        let Ok(vis) = visible_results(core, list).await else { continue };
        let items: Vec<Value> = vis
            .into_iter()
            .filter(|r| r["showId"].is_null() && !shown.contains(r["feedUrl"].as_str().unwrap_or("")))
            .take(EXT_ROW)
            .collect();
        if items.len() >= 4 {
            for r in &items {
                shown.insert(r["feedUrl"].as_str().unwrap_or("").to_string());
            }
            let mut sec = json!({ "key": key, "items": items });
            if let Some(g) = genre {
                sec["genre"] = json!(g);
            }
            out.push(sec);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genres() {
        assert_eq!(genre_of("True Crime"), Some(1488));
        assert_eq!(genre_by_pi_name("culture"), Some(1324));
        assert_eq!(genre_by_pi_name("Technology"), Some(1318));
        assert_eq!(genre_by_pi_name("Unknown"), None);
    }

    #[tokio::test]
    async fn merge() {
        let a = vec![json!({"id": 1, "feedUrl": "https://a"}), json!({"id": 2, "feedUrl": "https://b"})];
        let b = vec![json!({"id": "pi:9", "itunesId": 1, "source": "pi", "feedUrl": "https://other"}), json!({"id": "pi:8", "source": "pi", "feedUrl": "https://c"})];
        let out = from_sources(vec![Box::pin(async move { Ok(a) }), Box::pin(async move { Ok(b) })]).await.unwrap();
        let urls: Vec<&str> = out.iter().map(|r| r["feedUrl"].as_str().unwrap()).collect();
        assert_eq!(urls, ["https://a", "https://b", "https://c"]);
    }
}
