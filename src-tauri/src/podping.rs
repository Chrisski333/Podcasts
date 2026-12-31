//! Podping (since 3.5.4): new episodes at once instead of at the next update round. Podcast hosts that support Podping (Buzzsprout,
//! Podbean, RSS.com, Transistor, Captivate, Blubrry, Castopod and many more) announce every change of a feed within seconds on the Hive
//! blockchain: a message with the feed addresses ('iris'). The program listens to the public stream of these messages (a WebSocket of
//! the Podping project that sends only Podping messages, PODPING_URL) and updates a subscribed podcast as soon as its feed address
//! appears - with everything an update does (new episodes, notification, automatic download, Up Next).
//!
//! - Privacy: the stream is the same for everyone; which podcasts are subscribed never leaves the device (the addresses are compared
//!   here). The server only sees that the program is connected.
//! - Setting 'podping' (on by default, per device). The connection is kept while the program runs (on phones: while it is open); after an
//!   error it is tried again after 5 seconds, doubling up to 10 minutes. The normal update rounds stay as they are - for podcasts
//!   without Podping and as a fall-back.
//! - A podcast is updated at most once per 60 seconds by Podping (several messages for the same feed come in a row), and not if its
//!   last update was less than 20 seconds ago.
//! - Message formats: Podping 1.x ({ "version": "1.0", "medium": "podcast", "reason": "update", "iris": [...] }), the older 0.x
//!   ({ "urls": [...] }) and the envelopes of the stream: every array 'iris' or 'urls' found anywhere in a message counts.
//! - Tests: in debug builds PODCASTS_PODPING_URL replaces the address of the stream (the end-to-end test runs its own) and switches off
//!   the pauses (see quick).

use crate::core::{Core, lock, now_ms};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The public Podping stream (only Podping messages, as JSON)
pub const PODPING_URL: &str = "wss://api.livewire.io/ws/podping";
/// Least time between two updates of the same podcast by Podping (ms)
const MIN_GAP: i64 = 60_000;

/// State of the connection for the settings
#[derive(Default)]
struct State {
    connected: bool,
    /// time of the last message of the stream, of the last podcast updated by Podping (ms) and its title
    last_msg: i64,
    last_hit: i64,
    last_title: String,
    /// updates started by Podping since the program start
    hits: u64,
    /// feed address (normalised) -> show id of the subscriptions, and when this map was read (ms)
    subs: HashMap<String, i64>,
    subs_at: i64,
    /// show id -> time of its last update by Podping (ms)
    done: HashMap<i64, i64>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = lock(&STATE);
    f(g.get_or_insert_with(State::default))
}

/// End-to-end test (debug build with PODCASTS_PODPING_URL): no pauses - the map of the subscriptions is read for every message, a
/// podcast refreshed a moment ago is refreshed again, and the refresh starts at once
fn quick() -> bool {
    cfg!(debug_assertions) && std::env::var_os("PODCASTS_PODPING_URL").is_some()
}

/// Address of the stream (see the top of this file)
fn url() -> String {
    if cfg!(debug_assertions)
        && let Ok(u) = std::env::var("PODCASTS_PODPING_URL")
        && !u.is_empty()
    {
        return u;
    }
    PODPING_URL.to_string()
}

/// All feed addresses in a message: the strings of every array named 'iris' or 'urls' (at any depth); a message may also be a list of
/// messages
pub fn iris(v: &Value) -> Vec<String> {
    let mut out = vec![];
    fn walk(v: &Value, out: &mut Vec<String>, depth: usize) {
        if depth > 8 {
            return;
        }
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    if (k == "iris" || k == "urls") && x.is_array() {
                        out.extend(x.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from));
                    } else if k == "json" && x.is_string() {
                        // (a custom_json operation of Hive carries the Podping as a JSON text)
                        if let Ok(inner) = serde_json::from_str::<Value>(x.as_str().unwrap_or("")) {
                            walk(&inner, out, depth + 1);
                        }
                    } else {
                        walk(x, out, depth + 1);
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out, depth + 1)),
            _ => {}
        }
    }
    walk(v, &mut out, 0);
    out.sort();
    out.dedup();
    out
}

/// The subscribed podcasts whose feed address is among `iris` (ids); the map of the subscriptions is read again at most every 10 s
/// (the stream brings a few messages a second; a podcast subscribed a moment ago is known after 10 s at the latest)
async fn matches(core: &Arc<Core>, iris: &[String]) -> Vec<i64> {
    if quick() || with(|s| now_ms() - s.subs_at > 10_000) {
        let subs = core
            .db
            .read(|c| {
                let mut st = c.prepare("SELECT id, feed_url FROM shows WHERE subscribed=1 AND feed_url NOT LIKE 'local:%'")?;
                let r = st.query_map([], |r| Ok((crate::feeds::norm_url(&r.get::<_, String>(1)?), r.get::<_, i64>(0)?)))?;
                Ok(r.filter_map(Result::ok).collect::<HashMap<_, _>>())
            })
            .await
            .unwrap_or_default();
        with(|s| {
            s.subs = subs;
            s.subs_at = now_ms();
        });
    }
    let mut ids: Vec<i64> = with(|s| iris.iter().filter_map(|u| s.subs.get(&crate::feeds::norm_url(u)).copied()).collect());
    ids.sort();
    ids.dedup();
    ids
}

/// Handles one message of the stream: updates the subscribed podcasts it names
async fn handle(core: &Arc<Core>, text: &str) {
    with(|s| s.last_msg = now_ms());
    let Ok(v) = serde_json::from_str::<Value>(text) else { return };
    let list = iris(&v);
    if list.is_empty() {
        return;
    }
    for id in matches(core, &list).await {
        let now = now_ms();
        let due = with(|s| {
            let ok = s.done.get(&id).is_none_or(|t| now - t >= MIN_GAP);
            if ok {
                s.done.insert(id, now);
            }
            ok
        });
        if !due {
            continue;
        }
        let recent = core
            .db
            .read(move |c| crate::db::one::<i64, _>(c, "SELECT COALESCE(last_refresh, 0) FROM shows WHERE id=?", [id]))
            .await
            .ok()
            .flatten()
            .unwrap_or(0);
        if now - recent < 20_000 && !quick() {
            continue;
        }
        let me = core.clone();
        tauri::async_runtime::spawn(async move {
            // (a moment's pause: the host may announce the feed a little before its servers deliver the new version)
            tokio::time::sleep(Duration::from_secs(if quick() { 0 } else { 5 })).await;
            if crate::updater::refresh(&me, id, true).await.is_ok() {
                let title = me.db.read(move |c| crate::db::one::<String, _>(c, "SELECT title FROM shows WHERE id=?", [id])).await.ok().flatten().unwrap_or_default();
                with(|s| {
                    s.hits += 1;
                    s.last_hit = now_ms();
                    s.last_title = title;
                });
                me.data_changed("feeds");
            }
        });
    }
}

/// Keeps the connection while the setting is on (started once at the program start, see lib.rs)
pub fn start(core: &Arc<Core>) {
    let core = core.clone();
    tauri::async_runtime::spawn(async move {
        let mut wait = 5u64;
        loop {
            if !core.set().b("podping") {
                tokio::time::sleep(Duration::from_secs(15)).await;
                continue;
            }
            match tokio_tungstenite::connect_async(url()).await {
                Ok((mut ws, _)) => {
                    with(|s| s.connected = true);
                    wait = 5;
                    loop {
                        // (every 30 s without a message: check the setting; after 5 minutes of silence the connection is made anew)
                        match tokio::time::timeout(Duration::from_secs(30), ws.next()).await {
                            Ok(Some(Ok(m))) => {
                                if m.is_text() {
                                    handle(&core, m.to_text().unwrap_or("")).await;
                                } else if m.is_close() {
                                    break;
                                }
                            }
                            Ok(Some(Err(_))) | Ok(None) => break,
                            Err(_) => {
                                if with(|s| now_ms() - s.last_msg > 300_000) {
                                    break;
                                }
                            }
                        }
                        if !core.set().b("podping") {
                            break;
                        }
                    }
                    let _ = ws.close(None).await;
                    with(|s| s.connected = false);
                }
                Err(_) => {
                    with(|s| s.connected = false);
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                    wait = (wait * 2).min(600);
                    continue;
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

/// State for the settings: { on, connected, hits, lastHit, lastTitle }
pub fn status(core: &Arc<Core>) -> Value {
    with(|s| json!({ "on": core.set().b("podping"), "connected": s.connected, "hits": s.hits, "lastHit": s.last_hit, "lastTitle": s.last_title }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_feed_addresses() {
        // Podping 1.x, wrapped as the stream sends it
        let v = json!({ "n": 1, "p": [{ "i": "tx", "p": { "version": "1.0", "medium": "podcast", "reason": "update",
            "iris": ["https://feeds.example.com/a.xml", "https://feeds.example.com/b.xml"] } }] });
        assert_eq!(iris(&v), vec!["https://feeds.example.com/a.xml", "https://feeds.example.com/b.xml"]);
        // the older format, and a Hive operation with the Podping as JSON text
        assert_eq!(iris(&json!({ "version": "0.3", "urls": ["https://x.org/f"] })), vec!["https://x.org/f"]);
        let op = json!(["custom_json", { "id": "pp_podcast_update", "json": "{\"version\":\"1.0\",\"iris\":[\"https://y.org/rss\"]}" }]);
        assert_eq!(iris(&op), vec!["https://y.org/rss"]);
        assert!(iris(&json!({ "hello": "world", "iris": "not a list" })).is_empty());
    }
}
