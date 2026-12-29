//! Comments on episodes (since 3.5.1): Podcasting 2.0 <podcast:socialInteract> names a post in a social network under which an episode is
//! discussed (see feedparse::Social, column episodes.social). For the protocol 'activitypub' (Mastodon and servers with its interface,
//! e.g. GoToSocial, Pleroma/Akkoma) the post and its replies are read through the public Mastodon API, without an account:
//!   GET https://<host>/api/v1/statuses/<id>          the post itself
//!   GET https://<host>/api/v1/statuses/<id>/context  its replies (descendants, in the order of the thread)
//! The id is the last part of the post's address (https://host/@user/123 or https://host/users/user/statuses/123). Other protocols
//! (e.g. Bluesky, Matrix, X), servers without this interface and posts that cannot be read give only the address, which the UI offers to
//! open in the browser; replying always happens there. 'disabled' means the podcaster switched comments off.
//!
//! The UI shows the comments read-only: author (name, handle, picture through the cover cache), time, text (HTML, cleaned by the UI's
//! sanitize) and the depth in the thread. Results are kept for 5 minutes per episode, so that opening a window again does not ask the
//! server again.

use crate::core::{Core, lock};
use crate::feedparse::Social;
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// At most this many replies are shown
const MAX_REPLIES: usize = 300;
/// How long a result is kept
const KEEP: Duration = Duration::from_secs(300);

static CACHE: Mutex<Option<HashMap<i64, (Instant, Value)>>> = Mutex::new(None);

/// Host and id of the post of a Mastodon-style address (None if it has none: then only the link is offered)
pub fn post_of(uri: &str) -> Option<(String, String)> {
    let u = url::Url::parse(uri).ok()?;
    let host = u.host_str()?.to_string();
    let host = match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host,
    };
    let id = u.path_segments()?.rfind(|s| !s.is_empty())?.to_string();
    // (ids are numbers on Mastodon, letters and digits on GoToSocial/Akkoma)
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) || id.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some((format!("{}://{host}", u.scheme()), id))
}

/// A post of the Mastodon API in the form for the UI
fn comment(v: &Value, depth: usize) -> Value {
    let a = &v["account"];
    let s = |x: &Value| x.as_str().unwrap_or("").to_string();
    json!({
        "id": s(&v["id"]), "depth": depth, "created": s(&v["created_at"]), "url": s(&v["url"]),
        "html": s(&v["content"]), "spoiler": s(&v["spoiler_text"]), "sensitive": v["sensitive"].as_bool().unwrap_or(false),
        "replies": v["replies_count"].as_i64().unwrap_or(0), "likes": v["favourites_count"].as_i64().unwrap_or(0),
        "author": { "name": if s(&a["display_name"]).trim().is_empty() { s(&a["username"]) } else { s(&a["display_name"]) },
                    "acct": s(&a["acct"]), "avatar": s(&a["avatar_static"]), "url": s(&a["url"]) },
    })
}

/// The post and its replies as the UI shows them: the replies get their depth in the thread (1 = answer to the post)
pub fn thread(root: &Value, descendants: &[Value]) -> (Value, Vec<Value>) {
    let mut depth: HashMap<String, usize> = HashMap::new();
    let root_id = root["id"].as_str().unwrap_or("").to_string();
    depth.insert(root_id, 0);
    let mut out = Vec::new();
    for d in descendants.iter().take(MAX_REPLIES) {
        let parent = d["in_reply_to_id"].as_str().unwrap_or("");
        let n = depth.get(parent).map(|x| x + 1).unwrap_or(1);
        depth.insert(d["id"].as_str().unwrap_or("").to_string(), n);
        out.push(comment(d, n));
    }
    (comment(root, 0), out)
}

/// GET of a JSON answer of the Mastodon API (15 seconds at most)
async fn get_json(core: &Arc<Core>, url: &str) -> Result<Value> {
    let res = core.http.get(url).header("Accept", "application/json").timeout(Duration::from_secs(15)).send().await?;
    if !res.status().is_success() {
        bail!("HTTP {}", res.status().as_u16());
    }
    Ok(res.json::<Value>().await?)
}

/// The comments of an episode: { protocol, url, account, disabled, root, comments, more, error } - protocol '' if the feed names no place
/// to discuss it; root/comments only for readable ActivityPub posts; more = there are more replies than shown; error = why they could
/// not be read (the UI then offers the link)
pub async fn of_episode(core: &Arc<Core>, id: i64) -> Result<Value> {
    if let Some((at, v)) = lock(&CACHE).as_ref().and_then(|c| c.get(&id)).cloned()
        && at.elapsed() < KEEP
    {
        return Ok(v);
    }
    let social: Vec<Social> = core
        .db
        .read(move |c| crate::db::one::<String, _>(c, "SELECT social FROM episodes WHERE id=?", [id]))
        .await?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    // (the first place by priority; an ActivityPub one is preferred, since only that one can be read here)
    let Some(s) = social.iter().find(|s| s.protocol == "activitypub").or_else(|| social.first()) else {
        return Ok(json!({ "protocol": "" }));
    };
    let mut out = json!({ "protocol": s.protocol, "url": s.uri, "account": s.account, "disabled": s.protocol == "disabled" });
    if s.protocol == "activitypub" {
        match read_thread(core, &s.uri).await {
            Ok((root, list, more)) => {
                out["root"] = root;
                out["comments"] = json!(list);
                out["more"] = json!(more);
            }
            Err(e) => out["error"] = json!(e.to_string()),
        }
    }
    lock(&CACHE).get_or_insert_with(HashMap::new).insert(id, (Instant::now(), out.clone()));
    Ok(out)
}

/// Reads a post and its replies through the Mastodon API
async fn read_thread(core: &Arc<Core>, uri: &str) -> Result<(Value, Vec<Value>, bool)> {
    let Some((base, pid)) = post_of(uri) else { bail!("unsupported") };
    let root = get_json(core, &format!("{base}/api/v1/statuses/{pid}")).await?;
    anyhow::ensure!(root["id"].is_string(), "unsupported");
    let ctx = get_json(core, &format!("{base}/api/v1/statuses/{pid}/context")).await?;
    let desc = ctx["descendants"].as_array().cloned().unwrap_or_default();
    let (root, list) = thread(&root, &desc);
    Ok((root, list, desc.len() > MAX_REPLIES))
}

/// Forgets the kept results (after a feed update the address may have changed; also for 'Reload' in the UI)
pub fn forget(id: Option<i64>) {
    let mut c = lock(&CACHE);
    match (c.as_mut(), id) {
        (Some(m), Some(id)) => {
            m.remove(&id);
        }
        (Some(m), None) => m.clear(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_addresses() {
        assert_eq!(post_of("https://podcastindex.social/@dave/108013847520053258"), Some(("https://podcastindex.social".into(), "108013847520053258".into())));
        assert_eq!(post_of("https://example.org/users/pod/statuses/01HABCD9/"), Some(("https://example.org".into(), "01HABCD9".into())));
        assert_eq!(post_of("http://127.0.0.1:8080/@pod/77"), Some(("http://127.0.0.1:8080".into(), "77".into())));
        assert_eq!(post_of("https://example.org/@pod"), None);
        assert_eq!(post_of("https://example.org/"), None);
    }

    #[test]
    fn depth_in_the_thread() {
        let acc = json!({ "display_name": "", "username": "anna", "acct": "anna@example.org", "avatar_static": "https://example.org/a.png", "url": "https://example.org/@anna" });
        let p = |id: &str, to: &str| json!({ "id": id, "in_reply_to_id": to, "content": "<p>Hi</p>", "account": acc, "created_at": "2026-01-01T10:00:00Z" });
        let (root, list) = thread(&p("1", ""), &[p("2", "1"), p("3", "2"), p("4", "1"), p("5", "x")]);
        assert_eq!(root["depth"], 0);
        assert_eq!(list.iter().map(|c| c["depth"].as_u64().unwrap()).collect::<Vec<_>>(), [1, 2, 1, 1]);
        assert_eq!(list[0]["author"]["name"], "anna");
        assert_eq!(list[0]["html"], "<p>Hi</p>");
    }
}
