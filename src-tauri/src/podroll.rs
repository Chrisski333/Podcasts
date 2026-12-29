//! Podroll (Podcasting 2.0 <podcast:podroll>): the podcasts a podcast recommends in its feed. The feed only names them by their global id
//! (<podcast:guid>, `feedGuid`) and/or their feed address (`feedUrl`), see PodrollItem in feedparse.rs (stored in shows.podroll). For
//! the display every entry is looked up:
//!   1. a show the program already knows (subscribed or opened as a preview) with the same feed address or guid - no network needed;
//!   2. else the cache (table ext_cache, 30 days; also "not found", so that broken entries are not looked up again and again);
//!   3. else by guid in Podcast Index (/podcasts/byguid; only with a Podcast Index key, see directory.rs);
//!   4. else by loading the feed itself (name, author and cover from it).
//!
//! Entries that cannot be resolved (only a guid and no Podcast Index key, a dead feed) are left out.
//!
//! Two places show the result: the show page (section "Recommended by <show>", podroll:show) and the start page (section "Recommended by
//! your podcasts": the podrolls of all subscriptions, without the podcasts already subscribed, the ones recommended most often first;
//! podroll:home). Both can be switched off with the setting `podroll` (on by default); then nothing is looked up at all.

use crate::core::Core;
use crate::db::rows;
use crate::feedparse::{PodrollItem, ReadResult};
use crate::feeds::norm_url;
use anyhow::Result;
use futures_util::future::join_all;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// Most podcasts in the start page section
const HOME_MAX: usize = 20;

/// The program's shows, to resolve entries without the network: by normalised feed address and by guid -> card
struct Known {
    by_url: HashMap<String, Value>,
    by_guid: HashMap<String, Value>,
}

/// Card of a podcast in the format of the directory results (see map_pi in directory.rs), which the UI shows with podCard
fn card(title: &str, author: &str, image: Option<&str>, feed_url: &str) -> Value {
    json!({ "id": format!("roll:{feed_url}"), "title": title, "author": author, "image": image, "feedUrl": feed_url, "source": "podroll" })
}

async fn known(core: &Arc<Core>) -> Result<Known> {
    let list = core.db.read(|c| rows(c, "SELECT feed_url, title, author, image_url, pod_guid FROM shows", [])).await?;
    let mut k = Known { by_url: HashMap::new(), by_guid: HashMap::new() };
    for s in &list {
        let c = card(crate::db::s(s, "title"), crate::db::s(s, "author"), s["image_url"].as_str(), crate::db::s(s, "feed_url"));
        let g = crate::db::s(s, "pod_guid");
        if !g.is_empty() {
            k.by_guid.insert(g.to_string(), c.clone());
        }
        k.by_url.insert(norm_url(crate::db::s(s, "feed_url")), c);
    }
    Ok(k)
}

/// Looks up one entry (see the steps at the top). None = not resolvable (for now: an error of the network is not cached, the entry is
/// looked up again next time).
async fn resolve(core: &Arc<Core>, it: &PodrollItem, k: &Known) -> Option<Value> {
    if !it.url.is_empty()
        && let Some(c) = k.by_url.get(&norm_url(&it.url))
    {
        return Some(c.clone());
    }
    if !it.guid.is_empty()
        && let Some(c) = k.by_guid.get(&it.guid)
    {
        return Some(c.clone());
    }
    let key = if it.guid.is_empty() { format!("podroll:u:{}", norm_url(&it.url)) } else { format!("podroll:g:{}", it.guid) };
    let it2 = it.clone();
    let v = crate::extras::cached(core, &key, || async move {
        if !it2.guid.is_empty() && crate::directory::pi_available() {
            let j = crate::directory::pi_get(core, "/podcasts/byguid", &[("guid", it2.guid.clone())]).await?;
            let f = &j["feed"];
            if f["url"].as_str().is_some_and(crate::feeds::is_web) && !crate::util::truthy(&f["dead"]) {
                let m = crate::directory::map_pi(f);
                return Ok(card(m["title"].as_str().unwrap_or(""), m["author"].as_str().unwrap_or(""), m["image"].as_str(), m["feedUrl"].as_str().unwrap_or("")));
            }
        }
        if it2.url.is_empty() {
            return Ok(Value::Null);
        }
        let fetched = crate::feeds::fetch_feed(core, &it2.url, None).await?;
        let url = fetched.moved_to.clone().unwrap_or_else(|| it2.url.clone());
        Ok(match crate::feeds::read_text(fetched.text, None).await {
            Ok(ReadResult::Feed(f)) if !f.show.title.trim().is_empty() => card(f.show.title.trim(), f.show.author.trim(), f.show.image.as_deref(), &url),
            // (no podcast feed: remembered as not resolvable)
            _ => Value::Null,
        })
    })
    .await
    .ok()?;
    v.is_object().then_some(v)
}

/// Resolves a list of entries (at the same time) and prepares the cards like the directory results (showId of a subscribed show; podcasts
/// the user excluded from suggestions are left out). Doubles (two entries leading to the same feed) are shown once.
async fn resolve_all(core: &Arc<Core>, items: &[PodrollItem]) -> Result<Vec<Value>> {
    let k = known(core).await?;
    let found: Vec<Value> = join_all(items.iter().map(|it| resolve(core, it, &k))).await.into_iter().flatten().collect();
    let mut seen = std::collections::HashSet::new();
    let unique: Vec<Value> = found.into_iter().filter(|c| seen.insert(norm_url(c["feedUrl"].as_str().unwrap_or("")))).collect();
    crate::directory::visible_results(core, unique).await
}

/// true if the podroll is shown (setting `podroll`)
fn enabled(core: &Arc<Core>) -> bool {
    core.set().b("podroll")
}

/// The podroll of a show as cards (podroll:show); [] if the show has none or the setting is off. The show itself is left out.
pub async fn of_show(core: &Arc<Core>, id: i64) -> Result<Vec<Value>> {
    if !enabled(core) {
        return Ok(vec![]);
    }
    let r = core.db.read(move |c| crate::db::row(c, "SELECT feed_url, podroll FROM shows WHERE id=?", [id])).await?;
    let Some(r) = r else { return Ok(vec![]) };
    let items: Vec<PodrollItem> = serde_json::from_str(crate::db::s(&r, "podroll")).unwrap_or_default();
    let own = norm_url(crate::db::s(&r, "feed_url"));
    Ok(resolve_all(core, &items).await?.into_iter().filter(|c| norm_url(c["feedUrl"].as_str().unwrap_or("")) != own).collect())
}

/// The section of the start page (podroll:home): podcasts from the podrolls of the subscribed shows that are not subscribed themselves,
/// the ones recommended by the most subscriptions first (then in the order of the podrolls). Each card names in `by` the subscribed shows
/// that recommend it. [] if there are none or the setting is off.
pub async fn home(core: &Arc<Core>) -> Result<Vec<Value>> {
    if !enabled(core) || !core.set().b("homeOn") {
        return Ok(vec![]);
    }
    let subs = core.db.read(|c| rows(c, "SELECT title, feed_url, pod_guid, podroll FROM shows WHERE subscribed=1 ORDER BY id", [])).await?;
    let sub_urls: std::collections::HashSet<String> = subs.iter().map(|s| norm_url(crate::db::s(s, "feed_url"))).collect();
    let sub_guids: std::collections::HashSet<&str> = subs.iter().map(|s| crate::db::s(s, "pod_guid")).filter(|g| !g.is_empty()).collect();
    // (entry key -> entry, recommending shows; in the order they first appear)
    let mut order: Vec<String> = vec![];
    let mut tally: HashMap<String, (PodrollItem, Vec<String>)> = HashMap::new();
    for s in &subs {
        let items: Vec<PodrollItem> = serde_json::from_str(crate::db::s(s, "podroll")).unwrap_or_default();
        for it in items {
            if (!it.url.is_empty() && sub_urls.contains(&norm_url(&it.url))) || (!it.guid.is_empty() && sub_guids.contains(it.guid.as_str())) {
                continue;
            }
            let key = if it.guid.is_empty() { norm_url(&it.url) } else { it.guid.clone() };
            let e = tally.entry(key.clone()).or_insert_with(|| {
                order.push(key.clone());
                (it.clone(), vec![])
            });
            let by = crate::db::s(s, "title").to_string();
            if !e.1.contains(&by) {
                e.1.push(by);
            }
        }
    }
    // (stable sort: most recommendations first, otherwise the order of appearance)
    order.sort_by_key(|k| std::cmp::Reverse(tally[k].1.len()));
    order.truncate(HOME_MAX * 2);
    let items: Vec<PodrollItem> = order.iter().map(|k| tally[k].0.clone()).collect();
    let k = known(core).await?;
    let mut cards = vec![];
    for (key, c) in order.iter().zip(join_all(items.iter().map(|it| resolve(core, it, &k))).await) {
        if let Some(mut c) = c {
            c["by"] = json!(tally[key].1);
            cards.push(c);
        }
    }
    let mut seen = std::collections::HashSet::new();
    let cards: Vec<Value> = cards.into_iter().filter(|c| seen.insert(norm_url(c["feedUrl"].as_str().unwrap_or("")))).collect();
    // (a podcast subscribed under another address of its feed is recognised only now, by the resolved address)
    let cards: Vec<Value> = crate::directory::visible_results(core, cards).await?.into_iter().filter(|c| c["showId"].is_null()).take(HOME_MAX).collect();
    Ok(if cards.is_empty() { vec![] } else { vec![json!({ "key": "podroll", "items": cards })] })
}
