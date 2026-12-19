//! Synchronisation with podcast apps on other devices through the gpodder protocol - e.g. AntennaPod (Android). Two kinds of servers:
//!   'nextcloud'  Nextcloud with the app 'GPodder Sync' (…/index.php/apps/gpoddersync): user name + app password of the Nextcloud
//!   'gpodder'    gpodder.net or a compatible server (API 2, e.g. oPodSync): user name + password; the program registers itself as a device
//!
//! Synchronised:
//!   subscriptions    in both directions. The first synchronisation joins both lists (nothing is removed); afterwards subscribing /
//!                    unsubscribing on one side is taken over by the other.
//!   playback state   'play' actions: position in seconds, total length; an episode played to the end counts as played. Taken over if
//!                    newer than the change here (time stamps pos_ts / played_ts, see db.rs). Episodes are recognised by their guid or the
//!                    address of the audio file within the podcast (feed address, normalised).
//!
//! The server returns changes 'since' a time stamp of its own; these time stamps and the time of the last upload are kept in the table
//! sync_meta ('gp_subs', 'gp_eps', 'gp_push'). Actions for episodes that are not known here yet (the feed was not updated yet) are kept in
//! the table gp_pending and tried again with the next rounds (for 30 days). Changes made here are uploaded: subscriptions whose sub_ts is
//! newer than the last upload, playback positions / played marks whose pos_ts / played_ts is newer - except the ones that came from the
//! server in the same round (no echo).
//!
//! Rounds: every 15 minutes, and 2 minutes after a change here (sync_meta 'dirty'), at the earliest; the first one 20 seconds after
//! switching on (or after the start).

use crate::core::{Core, lock, now_ms};
use crate::db::{exec, i, meta, rows, s, set_meta, tx};
use crate::feeds::{is_web, norm_url};
use anyhow::{Result, anyhow};
use base64::Engine as _;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

const PENDING_DAYS: i64 = 30;
/// Actions per upload
const CHUNK: usize = 500;
const EVERY_MS: i64 = 15 * 60_000;
const AFTER_CHANGE_MS: i64 = 2 * 60_000;

/// Account and device: service ('nextcloud' | 'gpodder'), server, user, password, device id and name
#[derive(Clone)]
pub struct GpCfg {
    pub service: String,
    pub server: String,
    pub user: String,
    pub pass: String,
    pub device_id: String,
    pub device_name: String,
}

/// State of the gpodder synchronisation
#[derive(Default)]
pub struct Gpodder {
    cfg: Mutex<Option<GpCfg>>,
    status: Mutex<Value>,
    /// Rounds run one after another
    running: tokio::sync::Mutex<()>,
    /// Time of the last round and value of 'dirty' at that time
    last: Mutex<(i64, i64)>,
}

/// An error with a code for the UI ('AUTH' = login failed, 'NOTFOUND' = wrong address)
fn coded(code: &str) -> anyhow::Error {
    anyhow!("{code}")
}

/// Time of an action: 'YYYY-MM-DDTHH:MM:SS' in UTC (the protocol writes no time zone) -> ms
pub fn parse_time(t: &str) -> i64 {
    let t = t.trim();
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(t) {
        return d.timestamp_millis();
    }
    chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S%.f").map(|d| d.and_utc().timestamp_millis()).unwrap_or(0)
}
/// ms -> 'YYYY-MM-DDTHH:MM:SS' (UTC)
pub fn fmt_time(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map(|d| d.format("%Y-%m-%dT%H:%M:%S").to_string()).unwrap_or_default()
}

impl Gpodder {
    pub fn status(&self) -> Value {
        let s = lock(&self.status).clone();
        if s.is_null() { json!({ "on": false }) } else { s }
    }

    fn set_status(&self, core: &Arc<Core>, p: Value) {
        let st = {
            let mut s = lock(&self.status);
            if !s.is_object() {
                *s = json!({});
            }
            if let (Some(m), Some(pm)) = (s.as_object_mut(), p.as_object()) {
                for (k, v) in pm {
                    m.insert(k.clone(), v.clone());
                }
            }
            s.clone()
        };
        core.emit("gp:status", st);
    }

    /// Switches the synchronisation on (cfg) or off (None); reset = the account changed: start again (as a first synchronisation)
    pub async fn configure(&self, core: &Arc<Core>, cfg: Option<GpCfg>, reset: bool) {
        let cfg = cfg.filter(|c| !c.service.is_empty() && !c.user.is_empty());
        if reset {
            let _ = core
                .db
                .write(|c| {
                    for k in ["gp_subs", "gp_eps", "gp_push"] {
                        set_meta(c, k, 0)?;
                    }
                    exec(c, "DELETE FROM gp_pending", [])?;
                    Ok(())
                })
                .await;
        }
        let st = match &cfg {
            Some(c) => json!({ "on": true, "service": c.service, "at": 0, "error": null }),
            None => json!({ "on": false }),
        };
        *lock(&self.cfg) = cfg;
        *lock(&self.status) = st.clone();
        // first round 20 seconds after switching on
        *lock(&self.last) = (now_ms() - EVERY_MS + 20_000, 0);
        core.emit("gp:status", st);
    }

    /// Called every minute: starts a round when it is due
    pub async fn tick(&self, core: &Arc<Core>) {
        if lock(&self.cfg).is_none() {
            return;
        }
        let dirty = core.db.read(|c| meta(c, "dirty")).await.unwrap_or(0);
        let now = now_ms();
        let (last, last_dirty) = *lock(&self.last);
        if now - last >= EVERY_MS || (dirty > last_dirty && now - last >= AFTER_CHANGE_MS) {
            *lock(&self.last) = (now, dirty);
            self.run(core).await;
        }
    }

    /// Runs a round now (also 'Synchronise now'); returns the state afterwards
    pub async fn run(&self, core: &Arc<Core>) -> Value {
        let _g = self.running.lock().await;
        let Some(cfg) = lock(&self.cfg).clone() else { return self.status() };
        {
            let dirty = core.db.read(|c| meta(c, "dirty")).await.unwrap_or(0);
            *lock(&self.last) = (now_ms(), dirty);
        }
        self.set_status(core, json!({ "busy": true }));
        match self.round(core, &cfg).await {
            Ok(pushed) => self.set_status(core, json!({ "busy": false, "at": now_ms(), "error": null, "pushed": pushed })),
            Err(e) => self.set_status(core, json!({ "busy": false, "error": e.to_string() })),
        }
        self.status()
    }

    async fn round(&self, core: &Arc<Core>, cfg: &GpCfg) -> Result<usize> {
        let api = Api { core: core.clone(), cfg: cfg.clone() };
        let since = core.db.read(|c| meta(c, "gp_push")).await?;
        let first = since == 0;
        let started = now_ms();
        let mut applied = Applied::default();
        if first {
            api.register().await?;
        }
        let subs_changed = sync_subs(core, &api, first, &mut applied).await?;
        let (eps, played) = sync_actions(core, &api, first, &mut applied).await?;
        push_subs(core, &api, first, since, &applied).await?;
        let pushed = push_actions(core, &api, first, since, &applied).await?;
        core.db.write(move |c| set_meta(c, "gp_push", started)).await?;
        if subs_changed || !eps.is_empty() {
            core.sync.applied(core, eps, played).await;
        }
        Ok(pushed)
    }
}

/// Shows and episodes changed by the server in this round (they are not uploaded again)
#[derive(Default)]
struct Applied {
    shows: HashSet<i64>,
    eps: HashSet<i64>,
}

/// Requests to the server
struct Api {
    core: Arc<Core>,
    cfg: GpCfg,
}

impl Api {
    fn base(&self) -> String {
        let s = self.cfg.server.trim().trim_end_matches('/');
        if self.cfg.service == "nextcloud" {
            format!("{}/index.php/apps/gpoddersync", s.trim_end_matches("/index.php"))
        } else if s.is_empty() {
            "https://gpodder.net".into()
        } else {
            s.into()
        }
    }
    fn enc(v: &str) -> String {
        percent_encoding::utf8_percent_encode(v, percent_encoding::NON_ALPHANUMERIC).to_string()
    }
    fn user(&self) -> String {
        Self::enc(&self.cfg.user)
    }
    fn dev(&self) -> String {
        Self::enc(&self.cfg.device_id)
    }
    fn nc(&self) -> bool {
        self.cfg.service == "nextcloud"
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
        let auth = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", self.cfg.user, self.cfg.pass));
        let mut r = self
            .core
            .http
            .request(method, format!("{}{path}", self.base()))
            .header("Authorization", format!("Basic {auth}"))
            .header("Accept", "application/json")
            .timeout(std::time::Duration::from_secs(60));
        if let Some(b) = body {
            r = r.json(&b);
        }
        let res = r.send().await?;
        match res.status().as_u16() {
            401 | 403 => return Err(coded("AUTH")),
            404 => return Err(coded("NOTFOUND")),
            c if !(200..300).contains(&c) => return Err(anyhow!("HTTP {c}")),
            _ => {}
        }
        let text = res.text().await?;
        if text.trim().is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_str(&text).map_err(|_| anyhow!("No gpodder server (answer is not JSON)"))
    }

    async fn get_subs(&self, since: i64) -> Result<Value> {
        let p = if self.nc() { format!("/subscriptions?since={since}") } else { format!("/api/2/subscriptions/{}/{}.json?since={since}", self.user(), self.dev()) };
        self.call(reqwest::Method::GET, &p, None).await
    }
    async fn put_subs(&self, add: Vec<String>, remove: Vec<String>) -> Result<Value> {
        let p = if self.nc() { "/subscription_change/create".into() } else { format!("/api/2/subscriptions/{}/{}.json", self.user(), self.dev()) };
        self.call(reqwest::Method::POST, &p, Some(json!({ "add": add, "remove": remove }))).await
    }
    async fn get_actions(&self, since: i64) -> Result<Value> {
        let p = if self.nc() { format!("/episode_action?since={since}") } else { format!("/api/2/episodes/{}.json?since={since}&aggregated=true", self.user()) };
        self.call(reqwest::Method::GET, &p, None).await
    }
    async fn put_actions(&self, list: &[Value]) -> Result<Value> {
        let p = if self.nc() { "/episode_action/create".into() } else { format!("/api/2/episodes/{}.json", self.user()) };
        self.call(reqwest::Method::POST, &p, Some(json!(list))).await
    }
    /// gpodder.net: registers this device (name and type), so that it appears in the account
    async fn register(&self) -> Result<()> {
        if !self.nc() {
            let p = format!("/api/2/devices/{}/{}.json", self.user(), self.dev());
            self.call(reqwest::Method::POST, &p, Some(json!({ "caption": self.cfg.device_name, "type": "desktop" }))).await?;
        }
        Ok(())
    }
}

/// Subscriptions from the server: subscribed elsewhere -> subscribe here (the feed is loaded); unsubscribed elsewhere -> unsubscribe here
/// (not with the first synchronisation, which only joins the lists)
async fn sync_subs(core: &Arc<Core>, api: &Api, first: bool, applied: &mut Applied) -> Result<bool> {
    let since = if first { 0 } else { core.db.read(|c| meta(c, "gp_subs")).await? };
    let r = api.get_subs(since).await?;
    let local: HashMap<String, (i64, bool)> = core
        .db
        .read(|c| rows(c, "SELECT id, feed_url, subscribed FROM shows", []))
        .await?
        .iter()
        .map(|x| (norm_url(s(x, "feed_url")), (i(x, "id"), i(x, "subscribed") == 1)))
        .collect();
    let mut changed = false;
    for url in r["add"].as_array().cloned().unwrap_or_default().iter().filter_map(Value::as_str) {
        if local.get(&norm_url(url)).is_some_and(|x| x.1) || !is_web(url) {
            continue;
        }
        if let Ok(x) = crate::feeds::load_feed(core, url, true).await
            && let Some(id) = x["showId"].as_i64()
        {
            applied.shows.insert(id);
            changed = true;
        }
    }
    if !first {
        for url in r["remove"].as_array().cloned().unwrap_or_default().iter().filter_map(Value::as_str) {
            let Some(&(id, true)) = local.get(&norm_url(url)) else { continue };
            core.db.write(move |c| exec(c, "UPDATE shows SET subscribed=0, auto_download=0 WHERE id=?", [id])).await?;
            applied.shows.insert(id);
            changed = true;
        }
    }
    if let Some(t) = r["timestamp"].as_i64() {
        core.db.write(move |c| set_meta(c, "gp_subs", t)).await?;
    }
    Ok(changed)
}

/// Uploads the subscriptions changed here (the first time: all subscriptions)
async fn push_subs(core: &Arc<Core>, api: &Api, first: bool, since: i64, applied: &Applied) -> Result<()> {
    let list = core
        .db
        .read(move |c| {
            if first {
                rows(c, "SELECT id, feed_url, subscribed FROM shows WHERE subscribed=1", [])
            } else {
                rows(c, "SELECT id, feed_url, subscribed FROM shows WHERE sub_ts > ?", [since])
            }
        })
        .await?;
    let (mut add, mut remove) = (vec![], vec![]);
    for x in list {
        if applied.shows.contains(&i(&x, "id")) || !is_web(s(&x, "feed_url")) {
            continue;
        }
        if i(&x, "subscribed") == 1 { &mut add } else { &mut remove }.push(s(&x, "feed_url").to_string());
    }
    if !add.is_empty() || !remove.is_empty() {
        api.put_subs(add, remove).await?;
    }
    Ok(())
}

/// Local episode of an action: podcast by feed address, episode by guid, otherwise by the audio address (with and without query)
fn find_episode(c: &Connection, a: &Value, shows: &HashMap<String, i64>) -> Result<Option<Value>> {
    let Some(&sid) = shows.get(&norm_url(s(a, "podcast"))) else { return Ok(None) };
    let guid = match &a["guid"] {
        Value::String(g) => g.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    if !guid.is_empty()
        && let Some(e) = crate::db::row(c, "SELECT * FROM episodes WHERE show_id=? AND guid=?", params![sid, guid])?
    {
        return Ok(Some(e));
    }
    let url = s(a, "episode");
    if url.is_empty() {
        return Ok(None);
    }
    if let Some(e) = crate::db::row(c, "SELECT * FROM episodes WHERE show_id=? AND audio_url=?", params![sid, url])? {
        return Ok(Some(e));
    }
    crate::db::row(
        c,
        "SELECT * FROM episodes WHERE show_id=? AND (CASE WHEN instr(audio_url,'?')>0 THEN substr(audio_url,1,instr(audio_url,'?')-1) ELSE audio_url END) = ?",
        params![sid, url.split('?').next().unwrap_or("")],
    )
}

/// Applies 'play' actions (the newest per episode) in one transaction; returns (changed ids, ids that became played, unknown episodes)
fn apply_actions(c: &Connection, actions: Vec<Value>, applied_eps: &mut HashSet<i64>) -> Result<(Vec<i64>, Vec<i64>, Vec<Value>)> {
    let shows: HashMap<String, i64> = rows(c, "SELECT id, feed_url FROM shows", [])?.iter().map(|x| (norm_url(s(x, "feed_url")), i(x, "id"))).collect();
    let mut newest: HashMap<String, (Value, i64)> = HashMap::new();
    for a in actions {
        if !a["action"].as_str().is_some_and(|x| x.eq_ignore_ascii_case("play")) || s(&a, "podcast").is_empty() || s(&a, "episode").is_empty() {
            continue;
        }
        let t = parse_time(s(&a, "timestamp"));
        let k = format!("{}\n{}", s(&a, "podcast"), s(&a, "episode"));
        if newest.get(&k).is_none_or(|o| t >= o.1) {
            newest.insert(k, (a, t));
        }
    }
    let (mut eps, mut played, mut rest) = (vec![], vec![], vec![]);
    tx(c, |c| {
        for (a, t) in newest.into_values() {
            let Some(e) = find_episode(c, &a, &shows)? else {
                rest.push(a);
                continue;
            };
            let id = i(&e, "id");
            let num = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|x| x.parse().ok())).unwrap_or(0.0);
            let pos = num(&a["position"]).max(0.0);
            let total = match num(&a["total"]) {
                x if x > 0.0 => x,
                _ => i(&e, "duration") as f64,
            };
            // played to the end (at most 10 seconds or 2 % before the end)
            let done = total > 0.0 && pos >= total - (total * 0.02).max(10.0);
            if done {
                if t > i(&e, "played_ts") && i(&e, "played") == 0 {
                    exec(
                        c,
                        "UPDATE episodes SET played=1, played_ts=?, position=0, pos_ts=MAX(pos_ts, ?), last_played=MAX(COALESCE(last_played,0), ?) WHERE id=?",
                        params![t, t, t, id],
                    )?;
                    eps.push(id);
                    played.push(id);
                    applied_eps.insert(id);
                }
            } else if t > i(&e, "pos_ts") && (pos - e["position"].as_f64().unwrap_or(0.0)).abs() >= 2.0 {
                let tot = total.round() as i64;
                exec(
                    c,
                    "UPDATE episodes SET position=?, pos_ts=?, last_played=MAX(COALESCE(last_played,0), ?), duration=CASE WHEN duration=0 AND ?>0 THEN ? ELSE duration END WHERE id=?",
                    params![pos, t, t, tot, tot, id],
                )?;
                if i(&e, "played") == 1 && t > i(&e, "played_ts") {
                    exec(c, "UPDATE episodes SET played=0, played_ts=? WHERE id=?", params![t, id])?;
                }
                eps.push(id);
                applied_eps.insert(id);
            }
        }
        Ok(())
    })?;
    Ok((eps, played, rest))
}

/// Episode actions from the server (plus the ones kept from earlier rounds, which come first so that the newer win)
async fn sync_actions(core: &Arc<Core>, api: &Api, first: bool, applied: &mut Applied) -> Result<(Vec<i64>, Vec<i64>)> {
    let since = if first { 0 } else { core.db.read(|c| meta(c, "gp_eps")).await? };
    let r = api.get_actions(since).await?;
    let new_actions = r["actions"].as_array().cloned().unwrap_or_default();
    let ts = r["timestamp"].as_i64();
    let mut ap = std::mem::take(&mut applied.eps);
    let (res, ap) = core
        .db
        .write(move |c| {
            let old: Vec<Value> = rows(c, "SELECT data FROM gp_pending", [])?.iter().filter_map(|p| serde_json::from_str(s(p, "data")).ok()).collect();
            let all: Vec<Value> = old.into_iter().chain(new_actions).collect();
            let (eps, played, rest) = apply_actions(c, all, &mut ap)?;
            tx(c, |c| {
                exec(c, "DELETE FROM gp_pending", [])?;
                for a in &rest {
                    if now_ms() - parse_time(s(a, "timestamp")) < PENDING_DAYS * 86_400_000 {
                        exec(c, "INSERT INTO gp_pending(data, at) VALUES(?, ?)", params![a.to_string(), now_ms()])?;
                    }
                }
                if let Some(t) = ts {
                    set_meta(c, "gp_eps", t)?;
                }
                Ok(())
            })?;
            Ok(((eps, played), ap))
        })
        .await?;
    applied.eps = ap;
    Ok(res)
}

/// Uploads the playback positions / played marks changed here (the first time: all of them)
async fn push_actions(core: &Arc<Core>, api: &Api, first: bool, since: i64, applied: &Applied) -> Result<usize> {
    let list = core
        .db
        .read(move |c| {
            let base = "SELECT e.id, e.guid, e.audio_url, e.position, e.duration, e.played, e.pos_ts, e.played_ts, s.feed_url FROM episodes e JOIN shows s ON s.id = e.show_id WHERE ";
            if first {
                rows(c, &format!("{base}(e.position > 0 OR e.played = 1) AND (e.pos_ts > 0 OR e.played_ts > 0)"), [])
            } else {
                rows(c, &format!("{base}(e.pos_ts > ? OR e.played_ts > ?)"), [since, since])
            }
        })
        .await?;
    let mut out = vec![];
    for e in list {
        if applied.eps.contains(&i(&e, "id")) || !is_web(s(&e, "audio_url")) {
            continue;
        }
        let total = e["duration"].as_f64().unwrap_or(0.0).round() as i64;
        let position = if i(&e, "played") == 1 {
            if total == 0 {
                continue;
            }
            total // played: position at the end
        } else if e["position"].as_f64().unwrap_or(0.0) > 0.0 {
            e["position"].as_f64().unwrap_or(0.0).round() as i64
        } else {
            continue; // (reset to the start: the protocol has no action for that)
        };
        let t = i(&e, "pos_ts").max(i(&e, "played_ts"));
        out.push(json!({
            "podcast": s(&e, "feed_url"), "episode": s(&e, "audio_url"), "guid": s(&e, "guid"), "action": "play",
            "timestamp": fmt_time(if t > 0 { t } else { now_ms() }), "started": 0, "position": position,
            "total": if total > 0 { total } else { position }, "device": api.cfg.device_id,
        }));
    }
    for ch in out.chunks(CHUNK) {
        api.put_actions(ch).await?;
    }
    Ok(out.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        let t = parse_time("2024-05-01T10:20:30");
        assert_eq!(fmt_time(t), "2024-05-01T10:20:30");
        assert_eq!(parse_time("2024-05-01T10:20:30Z"), t);
        assert_eq!(parse_time("2024-05-01T12:20:30+02:00"), t);
        assert_eq!(parse_time("nonsense"), 0);
    }
}
