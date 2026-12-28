//! Private feeds with a login (HTTP Basic authentication).
//!
//! Some podcasts (supporter feeds, internal company podcasts, feeds of a Nextcloud or a web space) are protected by a user name and a
//! password. The server answers 401 without them; the 'Add feed' window then asks for the login and tries again. The info window of a
//! podcast can set, change or remove it later.
//!
//! Storage: table feed_auth (show id -> user name, sealed password). The password itself goes into the key store of the system
//! (secrets.rs, name 'feed:<hash of the feed address>'); only the marker is in the database. Logins are not synchronised across devices -
//! every device asks for it itself.
//!
//! Use:
//!   - feeds::fetch_feed sends the login with every request of the feed (only to the host of the feed, not to redirect targets on other
//!     hosts).
//!   - Downloads and streaming send it to the host of the feed and its sister hosts of the same domain (e.g. feed on www.example.org,
//!     audio on media.example.org) - never to an unrelated host such as a public CDN.
//!   - Streaming of a private episode goes through the local media server (media.rs, address /<secret>/s/<id>), which adds the login: the
//!     media element of the WebView cannot send it itself.
//!
//! A login entered in the 'Add feed' window before the podcast exists is kept in PENDING (by feed address) until load_feed stored it.

use crate::core::{Core, lock};
use crate::db::{exec, one, rows, s};
use crate::feeds::norm_url;
use anyhow::Result;
use rusqlite::{Connection, params};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

/// User name and password
pub type Cred = (String, String);

/// Logins entered for a feed that is not stored yet (normalised feed address -> login)
static PENDING: LazyLock<Mutex<HashMap<String, Cred>>> = LazyLock::new(Default::default);

/// Remembers a login for a feed that is being added (see load_feed)
pub fn set_pending(url: &str, user: &str, pass: &str) {
    lock(&PENDING).insert(norm_url(url), (user.trim().to_string(), pass.to_string()));
}

/// Takes the login remembered for a feed out of PENDING
pub fn take_pending(url: &str) -> Option<Cred> {
    lock(&PENDING).remove(&norm_url(url))
}

/// Name of the secret of a feed in the key store
fn secret_name(feed_url: &str) -> String {
    format!("feed:{}", &crate::media::sha1_hex(&norm_url(feed_url))[..16])
}

/// Stores the login of a show (replaces an older one); an empty user name removes it
pub fn save(c: &Connection, show: i64, user: &str, pass: &str) -> Result<()> {
    let user = user.trim();
    if user.is_empty() {
        return clear(c, show);
    }
    let Some(url) = one::<String, _>(c, "SELECT feed_url FROM shows WHERE id=?", [show])? else { return Ok(()) };
    let marker = crate::secrets::seal(&secret_name(&url), pass);
    exec(c, "INSERT OR REPLACE INTO feed_auth(show_id, user, secret) VALUES(?, ?, ?)", params![show, user, marker])?;
    Ok(())
}

/// Removes the login of a show (also from the key store)
pub fn clear(c: &Connection, show: i64) -> Result<()> {
    if let Some(m) = one::<String, _>(c, "SELECT secret FROM feed_auth WHERE show_id=?", [show])? {
        crate::secrets::remove(&m);
    }
    exec(c, "DELETE FROM feed_auth WHERE show_id=?", [show])?;
    Ok(())
}

/// The user name of a show's login (for the info window; the password is never given to the UI)
pub fn user_of(c: &Connection, show: i64) -> Result<Option<String>> {
    one(c, "SELECT user FROM feed_auth WHERE show_id=?", [show])
}

/// The login of a feed address: one entered right now in the 'Add feed' window, otherwise the stored one of a show with this address
pub async fn for_url(core: &Arc<Core>, url: &str) -> Option<Cred> {
    let key = norm_url(url);
    if let Some(c) = lock(&PENDING).get(&key) {
        return Some(c.clone());
    }
    let list = core.db.read(|c| rows(c, "SELECT a.user, a.secret, s.feed_url FROM feed_auth a JOIN shows s ON s.id = a.show_id", [])).await.ok()?;
    list.iter().find(|r| norm_url(s(r, "feed_url")) == key).map(|r| (s(r, "user").to_string(), crate::secrets::open(s(r, "secret"))))
}

/// The login of the show of an episode and the address of its feed (None if the podcast has none)
pub async fn for_episode(core: &Arc<Core>, ep: i64) -> Option<(Cred, String)> {
    let r = core
        .db
        .read(move |c| crate::db::row(c, "SELECT a.user, a.secret, s.feed_url FROM episodes e JOIN shows s ON s.id = e.show_id JOIN feed_auth a ON a.show_id = s.id WHERE e.id=?", [ep]))
        .await
        .ok()??;
    Some(((s(&r, "user").to_string(), crate::secrets::open(s(&r, "secret"))), s(&r, "feed_url").to_string()))
}

/// Login and feed address of the podcast of a live broadcast (live_items), if it has a login
pub async fn for_live(core: &Arc<Core>, live: i64) -> Option<(Cred, String)> {
    let r = core
        .db
        .read(move |c| crate::db::row(c, "SELECT a.user, a.secret, s.feed_url FROM live_items l JOIN shows s ON s.id = l.show_id JOIN feed_auth a ON a.show_id = s.id WHERE l.id=?", [live]))
        .await
        .ok()??;
    Some(((s(&r, "user").to_string(), crate::secrets::open(s(&r, "secret"))), s(&r, "feed_url").to_string()))
}

/// Does the podcast of this episode have a login?
pub async fn is_private(core: &Arc<Core>, ep: i64) -> bool {
    core.db
        .read(move |c| one::<i64, _>(c, "SELECT 1 FROM episodes e JOIN feed_auth a ON a.show_id = e.show_id WHERE e.id=?", [ep]))
        .await
        .ok()
        .flatten()
        .is_some()
}

/// The last two labels of a host name ('media.example.org' -> 'example.org'); an IP address or a single label stays as it is
fn site(host: &str) -> String {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if h.parse::<std::net::IpAddr>().is_ok() || h.starts_with('[') {
        return h;
    }
    let labels: Vec<&str> = h.split('.').collect();
    if labels.len() <= 2 { h } else { labels[labels.len() - 2..].join(".") }
}

/// May the login of a feed at `feed_url` be sent to `target`? Only to the same host, or (for downloads and streaming) to a host of the
/// same domain. (For country domains such as example.co.uk 'co.uk' would be too wide - there only the same host counts.)
pub fn may_send(feed_url: &str, target: &str, same_site: bool) -> bool {
    let (Ok(a), Ok(b)) = (url::Url::parse(feed_url), url::Url::parse(target)) else { return false };
    let (Some(ha), Some(hb)) = (a.host_str(), b.host_str()) else { return false };
    if ha.eq_ignore_ascii_case(hb) {
        return true;
    }
    if !same_site {
        return false;
    }
    let sa = site(ha);
    // (a second-level part of 2-3 letters such as co.uk / com.au is a public suffix: no sister hosts there)
    let first = sa.split('.').next().unwrap_or("");
    sa.contains('.') && first.len() > 3 && sa == site(hb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_rules() {
        assert!(may_send("https://www.example.org/feed", "https://www.example.org/a.mp3", false));
        assert!(!may_send("https://www.example.org/feed", "https://media.example.org/a.mp3", false));
        assert!(may_send("https://www.example.org/feed", "https://media.example.org/a.mp3", true));
        assert!(!may_send("https://www.example.org/feed", "https://cdn.other.net/a.mp3", true));
        assert!(!may_send("https://a.example.co.uk/feed", "https://b.example.co.uk/a.mp3", true));
        assert!(!may_send("https://example.org/feed", "https://evil-example.org/a.mp3", true));
        assert!(!may_send("https://10.0.0.1/feed", "https://10.0.0.2/a.mp3", true));
    }

    #[test]
    fn pending() {
        set_pending("https://Example.org/feed/", "  me ", "pw");
        assert_eq!(take_pending("https://example.org/feed"), Some(("me".into(), "pw".into())));
        assert_eq!(take_pending("https://example.org/feed"), None);
    }
}
