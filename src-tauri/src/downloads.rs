//! Downloads of episodes: a queue with adjustable parallelism (setting dlParallel), progress, cancelling, deleting - plus the download
//! rules (automatic deletion, number per podcast, storage limit) and the automatic downloads that wait for the right moment.
//!
//! Files are stored in a sub folder per podcast: <download folder>/<podcast name>/<episode id>.<extension>. A download is written to a
//! '.part' file first and renamed when it is complete, so a broken download never looks like a finished one.

use crate::core::{lock, now_ms, Core};
use crate::db::{self, exec, one, row, rows};
use futures_util::StreamExt;
use rusqlite::params;
use serde_json::json;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

/// State of a running or waiting download
#[derive(Clone)]
pub struct DlState {
    pub cancel: CancellationToken,
    pub received: u64,
    pub total: u64,
    /// 'queued' or 'downloading'
    pub state: &'static str,
}

#[derive(Default)]
pub struct Downloads {
    /// Running and waiting downloads (episode id -> state)
    pub active: std::sync::Mutex<HashMap<i64, DlState>>,
    /// Waiting downloads in their order
    queue: std::sync::Mutex<VecDeque<i64>>,
    /// The storage limit is reached: automatic downloads wait (see apply_rules)
    over_limit: AtomicBool,
    /// Generation of the timer of schedule_rules
    rules_gen: AtomicU64,
    /// Automatic downloads that wait (loaded from dl-pending.json on first use)
    pending: std::sync::Mutex<Option<BTreeSet<i64>>>,
    pumping: AtomicBool,
}

/// MIME type of a media file by its extension (for serving downloaded files) - None for unknown extensions
pub fn mime_of(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        _ => return None,
    })
}

/// Characters that must not appear in a folder name, taken together for all systems so that the folders look the same everywhere and
/// can be moved between systems: Windows forbids \ / : * ? " < > | and control characters; macOS / and : ; Linux / and NUL.
fn bad_folder_char(c: char) -> bool {
    matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || (c as u32) < 0x20
}

/// Turns a podcast name into the name of its download folder. Every character that is not allowed in a folder name is replaced by a space -
/// except that no double space is created: if the character stands next to a space, at the beginning or at the end of the name, it is
/// simply removed, and if that makes two spaces meet, one of them is dropped. Further rules for all systems: leading dots (hidden folders,
/// '.' and '..') and leading/trailing spaces and trailing dots (not allowed on Windows) are cut off, reserved Windows device names get an
/// underscore, the name is shortened to 200 bytes (UTF-8), and an empty result becomes 'Podcast'.
/// Examples: 'A: B' -> 'A B', 'A:B' -> 'A B', 'News?' -> 'News', 'Tales / Part 2' -> 'Tales Part 2', '.hidden' -> 'hidden'.
pub fn folder_name(title: &str) -> String {
    let chars: Vec<char> = title.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if !bad_folder_char(ch) {
            out.push(ch);
            i += 1;
            continue;
        }
        let at_end = i == chars.len() - 1;
        let next_space = chars.get(i + 1) == Some(&' ');
        let after_space = out.is_empty() || out.ends_with(' ');
        if after_space || at_end || next_space {
            if after_space && next_space {
                i += 1; // the space after the removed character would be a second one: drop it
            }
            i += 1;
            continue;
        }
        out.push(' ');
        i += 1;
    }
    let mut out = out.trim_start_matches(['.', ' ']).to_string();
    while out.len() > 200 {
        out.pop();
    }
    let mut out = out.trim_end_matches(['.', ' ']).to_string();
    if out.is_empty() {
        out = "Podcast".into();
    }
    let lower = out.to_lowercase();
    let reserved = ["con", "prn", "aux", "nul"].contains(&lower.as_str())
        || (lower.len() == 4 && (lower.starts_with("com") || lower.starts_with("lpt")) && matches!(lower.as_bytes()[3], b'1'..=b'9'));
    if reserved {
        out.push('_');
    }
    out
}

/// Removes a download folder if it is empty (a folder that still contains files is left alone); never touches the download roots
fn remove_if_empty(core: &Core, dir: &Path) {
    if dir == core.dl_dir() || dir == core.dl_default {
        return;
    }
    let _ = std::fs::remove_dir(dir);
}

/// Queues the download of an episode (episodes that are already downloaded or in progress are ignored)
pub async fn start(core: &Arc<Core>, id: i64) {
    let ep = core.db.read(move |c| row(c, "SELECT dl_state FROM episodes WHERE id=?", [id])).await.ok().flatten();
    let Some(ep) = ep else { return };
    if db::s(&ep, "dl_state") == "done" {
        return;
    }
    {
        let mut a = lock(&core.dl.active);
        if a.contains_key(&id) {
            return;
        }
        a.insert(id, DlState { cancel: CancellationToken::new(), received: 0, total: 0, state: "queued" });
    }
    lock(&core.dl.queue).push_back(id);
    let _ = core.db.write(move |c| exec(c, "UPDATE episodes SET dl_state='queued' WHERE id=?", [id]).map(|_| ())).await;
    core.emit("dl:state", json!({ "id": id, "state": "queued" }));
    core.data_changed("dl"); // lets the Downloads view (which lists running downloads too) pick the new entry up
    crate::platform::show_dl_progress(core);
    crate::platform::keep_awake(core);
    pump(core);
}

/// Starts waiting downloads as long as fewer than dlParallel run (also called after the setting was raised)
pub fn pump(core: &Arc<Core>) {
    let cap = core.set().i("dlParallel").max(1) as usize;
    loop {
        let next = {
            let a = lock(&core.dl.active);
            let running = a.values().filter(|s| s.state == "downloading").count();
            if running >= cap {
                return;
            }
            let mut q = lock(&core.dl.queue);
            loop {
                match q.pop_front() {
                    Some(id) if a.contains_key(&id) => break Some(id),
                    Some(_) => continue, // (cancelled in the meantime)
                    None => break None,
                }
            }
        };
        let Some(id) = next else { return };
        if let Some(s) = lock(&core.dl.active).get_mut(&id) {
            s.state = "downloading";
        }
        let me = core.clone();
        tauri::async_runtime::spawn(async move { run(&me, id).await });
    }
}

/// Runs a download: streams the file into a .part file (progress messages at most every 250 ms) and renames it when done. The file goes
/// into the podcast's own sub folder (see folder_name). On error or cancelling the partial file is deleted.
async fn run(core: &Arc<Core>, id: i64) {
    let Some(st) = lock(&core.dl.active).get(&id).cloned() else { return };
    if st.cancel.is_cancelled() {
        return finish(core, id, "cancel", None).await;
    }
    let info = core
        .db
        .write(move |c| {
            exec(c, "UPDATE episodes SET dl_state='downloading' WHERE id=?", [id])?;
            // (the file to play: another version of the file if one was chosen, see alternates.rs)
            row(c, "SELECT CASE WHEN e.media_url <> '' THEN e.media_url ELSE e.audio_url END AS audio_url, s.title AS show_title FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.id=?", [id])
        })
        .await
        .ok()
        .flatten();
    let Some(info) = info else { return finish(core, id, "error", Some("missing".into())).await };
    core.emit("dl:state", json!({ "id": id, "state": "downloading", "received": 0, "total": 0 }));
    let mut part: Option<PathBuf> = None;
    let res = tokio::select! {
        r = download(core, id, db::s(&info, "audio_url"), db::s(&info, "show_title"), &mut part) => r,
        _ = st.cancel.cancelled() => Err(anyhow::anyhow!("cancelled")),
    };
    match res {
        Ok((path, size)) => {
            let p = path.to_string_lossy().into_owned();
            // An episode that was already played when it is downloaded is kept (dl_keep = 1): it must not vanish by the automatic deletion
            let _ = core
                .db
                .write(move |c| {
                    exec(
                        c,
                        "UPDATE episodes SET dl_state='done', dl_path=?, dl_size=?, dl_at=?, dl_keep=CASE WHEN played=1 THEN 1 ELSE dl_keep END WHERE id=?",
                        params![p, size as i64, now_ms(), id],
                    )
                    .map(|_| ())
                })
                .await;
            finish(core, id, "done", None).await;
            schedule_rules(core);
            // (with 'trAuto': a transcript made on this device for an episode without one, see whisper.rs)
            crate::whisper::after_download(core, id).await;
        }
        Err(e) => {
            if let Some(p) = part {
                let _ = tokio::fs::remove_file(&p).await;
                if let Some(d) = p.parent() {
                    remove_if_empty(core, d);
                }
            }
            let kind = if st.cancel.is_cancelled() { "cancel" } else { "error" };
            finish(core, id, kind, Some(e.to_string())).await;
        }
    }
}

/// The download itself: returns the final file and its size. `part` receives the path of the partial file as soon as it exists.
async fn download(core: &Arc<Core>, id: i64, url: &str, show_title: &str, part: &mut Option<PathBuf>) -> anyhow::Result<(PathBuf, u64)> {
    let mut req = core.http.get(url);
    // private feed (see auth.rs): the login goes to the host of the feed and its sister hosts of the same domain
    if let Some(((u, p), feed)) = crate::auth::for_episode(core, id).await
        && crate::auth::may_send(&feed, url, true)
    {
        req = req.basic_auth(u, Some(p));
    }
    let res = req.send().await.map_err(|e| anyhow::anyhow!(crate::feeds::net_error(&e)))?;
    if !res.status().is_success() {
        anyhow::bail!("HTTP {}", res.status().as_u16());
    }
    let total = res.content_length().unwrap_or(0);
    // File extension: from the address (after redirects), otherwise from the Content-Type of the server
    let mut ext = Path::new(res.url().path()).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if mime_of(&ext).is_none() {
        let ct = res.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
        ext = if ct.contains("mpeg") {
            "mp3"
        } else if ct.contains("mp4") {
            if ct.starts_with("video") { "mp4" } else { "m4a" }
        } else if ct.contains("webm") {
            "webm"
        } else if ct.contains("ogg") {
            "ogg"
        } else {
            "mp3"
        }
        .into();
    }
    let dir = core.dl_dir().join(folder_name(show_title));
    tokio::fs::create_dir_all(&dir).await?;
    let final_path = dir.join(format!("{id}.{ext}"));
    let part_path = dir.join(format!("{id}.{ext}.part"));
    *part = Some(part_path.clone());
    let mut file = tokio::fs::File::create(&part_path).await?;
    let mut stream = res.bytes_stream();
    let mut received: u64 = 0;
    let mut last = Instant::now();
    if let Some(s) = lock(&core.dl.active).get_mut(&id) {
        s.total = total;
    }
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| anyhow::anyhow!(crate::feeds::net_error(&e)))?;
        file.write_all(&chunk).await?;
        received += chunk.len() as u64;
        if let Some(s) = lock(&core.dl.active).get_mut(&id) {
            s.received = received;
        }
        if last.elapsed() > Duration::from_millis(250) {
            last = Instant::now();
            core.emit("dl:progress", json!({ "id": id, "received": received, "total": total }));
            crate::platform::show_dl_progress(core);
        }
    }
    file.flush().await?;
    drop(file);
    tokio::fs::rename(&part_path, &final_path).await?;
    Ok((final_path, received))
}

/// Cleans up after a download ends, sets the state in the database and informs the UI
async fn finish(core: &Arc<Core>, id: i64, result: &str, error: Option<String>) {
    lock(&core.dl.active).remove(&id);
    crate::platform::show_dl_progress(core);
    crate::platform::keep_awake(core);
    if result != "done" {
        let _ = core.db.write(move |c| exec(c, "UPDATE episodes SET dl_state=NULL WHERE id=?", [id]).map(|_| ())).await;
    }
    let state = match result {
        "done" => json!("done"),
        "error" => json!("error"),
        _ => json!(null),
    };
    core.emit("dl:state", json!({ "id": id, "state": state, "error": error }));
    core.data_changed("dl");
    pump(core);
}

/// Cancels a running or waiting download
pub fn cancel(core: &Arc<Core>, id: i64) {
    let st = lock(&core.dl.active).get(&id).cloned();
    if let Some(s) = st {
        s.cancel.cancel();
        if s.state == "queued" {
            // (a waiting download has no task yet that would clean up)
            let me = core.clone();
            tauri::async_runtime::spawn(async move { finish(&me, id, "cancel", None).await });
        }
    }
}

/// Deletes the downloaded file and resets the download state of the episode
pub async fn remove(core: &Arc<Core>, id: i64) {
    // (the files of local podcasts belong to the user: never deleted, they stay 'downloaded' - see local.rs)
    let local = core
        .db
        .read(move |c| one::<i64, _>(c, "SELECT 1 FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.id=? AND s.feed_url LIKE 'local:%'", [id]))
        .await
        .ok()
        .flatten()
        .is_some();
    if local {
        return;
    }
    let path = core.db.read(move |c| one::<String, _>(c, "SELECT dl_path FROM episodes WHERE id=?", [id])).await.ok().flatten();
    if let Some(p) = path {
        let p = PathBuf::from(p);
        if tokio::fs::remove_file(&p).await.is_ok()
            && let Some(d) = p.parent() {
                remove_if_empty(core, d);
            }
    }
    let _ = core
        .db
        .write(move |c| exec(c, "UPDATE episodes SET dl_state=NULL, dl_path=NULL, dl_size=NULL, dl_at=NULL, dl_keep=0 WHERE id=?", [id]).map(|_| ()))
        .await;
    core.emit("dl:state", json!({ "id": id, "state": null }));
    core.data_changed("dl");
}

/// Deletes the download of an episode that has been played - but only if the setting 'delete after playing' is on (at once; with a number
/// of days the download rules delete it later), the episode is downloaded and the user did not mark it to be kept (dl_keep).
pub async fn auto_delete_after_play(core: &Arc<Core>, id: i64) {
    let (on, days) = {
        let s = core.set();
        (s.b("autoDeleteDl"), s.i("autoDeleteDays"))
    };
    if !on {
        return;
    }
    if days > 0 {
        schedule_rules(core);
        return;
    }
    let ep = core.db.read(move |c| row(c, "SELECT dl_state, dl_keep FROM episodes WHERE id=?", [id])).await.ok().flatten();
    if let Some(e) = ep
        && db::s(&e, "dl_state") == "done" && db::i(&e, "dl_keep") == 0 {
            remove(core, id).await;
        }
}

/* ---------- Download rules ---------- */
// Storage rules (applied after every finished download, after playing, when a setting changes and every 10 minutes):
//   - played downloads are deleted autoDeleteDays days after playing (with 'delete after playing' on)
//   - per podcast only the newest N downloads are kept (dlKeepN, or the podcast's own number shows.dl_keep_n)
//   - storage limit (dlMaxGB): above it the played downloads are deleted, the longest played first; if that is not enough, automatic
//     downloads wait until there is space again (downloads started by hand always run)
// Never deleted by the rules: the files of local podcasts (local.rs, not counted either), downloads marked 'keep' (dl_keep), the episode that is loaded in the player, and - for the number per
// podcast and the storage limit - saved episodes and the ones in 'Up next'.

/// Applies the rules 1.5 seconds after the last call
pub fn schedule_rules(core: &Arc<Core>) {
    let generation = core.dl.rules_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let me = core.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        if me.dl.rules_gen.load(Ordering::SeqCst) == generation {
            apply_rules(&me).await;
        }
    });
}

pub async fn apply_rules(core: &Arc<Core>) {
    let (auto_del, days, keep_n, max_gb) = {
        let s = core.set();
        (s.b("autoDeleteDl"), s.i("autoDeleteDays"), s.i("dlKeepN"), s.i("dlMaxGB"))
    };
    let current = lock(&core.misc).current_ep;
    let res = core
        .db
        .read(move |c| {
            let now = now_ms();
            let in_queue: BTreeSet<i64> = db::col(c, "SELECT episode_id FROM queue", [])?.into_iter().collect();
            let mut del: BTreeSet<i64> = BTreeSet::new();
            if auto_del && days > 0 {
                for id in db::col::<i64, _>(
                    c,
                    "SELECT e.id FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.dl_state='done' AND e.played=1 AND e.dl_keep=0 AND e.played_ts > 0
                     AND e.played_ts < ? AND s.feed_url NOT LIKE 'local:%'",
                    [now - days * 86_400_000],
                )? {
                    if id != current {
                        del.insert(id);
                    }
                }
            }
            let rs = rows(
                c,
                "SELECT e.id, e.show_id, e.saved, e.dl_keep, e.dl_size, e.played, e.played_ts, COALESCE(s.dl_keep_n, ?) AS n FROM episodes e
                 JOIN shows s ON s.id = e.show_id WHERE e.dl_state='done' AND s.feed_url NOT LIKE 'local:%' ORDER BY e.show_id, e.pub_date DESC, e.id DESC",
                [keep_n],
            )?;
            let kept = |r: &serde_json::Value| {
                let id = db::i(r, "id");
                db::i(r, "dl_keep") != 0 || db::i(r, "saved") != 0 || id == current || in_queue.contains(&id)
            };
            let (mut show, mut rank) = (-1, 0);
            for r in &rs {
                if db::i(r, "show_id") != show {
                    show = db::i(r, "show_id");
                    rank = 0;
                }
                rank += 1;
                let n = db::i(r, "n");
                if n > 0 && rank > n && !kept(r) {
                    del.insert(db::i(r, "id"));
                }
            }
            let mut over = false;
            if max_gb > 0 {
                let limit = max_gb * 1_000_000_000;
                let mut total: i64 = rs.iter().filter(|r| !del.contains(&db::i(r, "id"))).map(|r| db::i(r, "dl_size")).sum();
                let mut played: Vec<&serde_json::Value> =
                    rs.iter().filter(|r| db::i(r, "played") != 0 && !del.contains(&db::i(r, "id")) && !kept(r)).collect();
                played.sort_by_key(|r| db::i(r, "played_ts"));
                for r in played {
                    if total <= limit {
                        break;
                    }
                    del.insert(db::i(r, "id"));
                    total -= db::i(r, "dl_size");
                }
                over = total > limit;
            }
            Ok((del, over))
        })
        .await;
    let Ok((del, over)) = res else { return };
    core.dl.over_limit.store(over, Ordering::SeqCst);
    for id in del {
        if !lock(&core.dl.active).contains_key(&id) {
            remove(core, id).await;
        }
    }
    if !over {
        pump_pending(core).await;
    }
}

/* ---------- Automatic downloads that wait ---------- */
// Automatic downloads (new episodes of podcasts with automatic downloads) wait while the connection is metered (dlNoMetered), the time is
// outside the chosen window (dlTimeOn) or the storage limit is reached; waiting episodes are kept in dl-pending.json and start as soon as
// everything allows it (checked every minute).

fn pending_file(core: &Core) -> PathBuf {
    core.data.join("dl-pending.json")
}

fn with_pending<T>(core: &Core, f: impl FnOnce(&mut BTreeSet<i64>) -> T) -> T {
    let mut p = lock(&core.dl.pending);
    if p.is_none() {
        let set = std::fs::read_to_string(pending_file(core))
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<i64>>(&t).ok())
            .map(|v| v.into_iter().collect())
            .unwrap_or_default();
        *p = Some(set);
    }
    f(p.as_mut().unwrap())
}

fn save_pending(core: &Core) {
    let list: Vec<i64> = with_pending(core, |p| p.iter().rev().take(300).copied().collect());
    let _ = std::fs::write(pending_file(core), serde_json::to_string(&list).unwrap_or_default());
}

/// Number of waiting automatic downloads
pub fn pending_count(core: &Core) -> usize {
    with_pending(core, |p| p.len())
}

/// Minutes of the day of 'HH:MM'
fn minutes(hm: &str) -> u32 {
    let mut it = hm.split(':').map(|x| x.parse::<u32>().unwrap_or(0));
    it.next().unwrap_or(0) * 60 + it.next().unwrap_or(0)
}

/// Is the current time inside the window of automatic downloads (if one is set)?
fn in_dl_window(core: &Core) -> bool {
    use chrono::Timelike;
    let s = core.set();
    if !s.b("dlTimeOn") {
        return true;
    }
    let now = chrono::Local::now();
    let m = now.hour() * 60 + now.minute();
    let (from, to) = (minutes(&s.s("dlFrom")), minutes(&s.s("dlTo")));
    from == to || if from < to { m >= from && m < to } else { m >= from || m < to }
}

/// Why automatic downloads wait right now: 'time', 'limit', 'metered' or '' (they may run)
pub async fn auto_dl_block(core: &Arc<Core>) -> &'static str {
    if !in_dl_window(core) {
        return "time";
    }
    if core.dl.over_limit.load(Ordering::SeqCst) {
        return "limit";
    }
    if core.set().b("dlNoMetered") && crate::netkind::connection_kind().await == "metered" {
        return "metered";
    }
    ""
}

/// Is the storage limit reached?
pub fn over_limit(core: &Core) -> bool {
    core.dl.over_limit.load(Ordering::SeqCst)
}

/// New episodes of podcasts with automatic downloads: noted and started as soon as the rules allow it
pub fn auto_download(core: &Arc<Core>, ids: Vec<i64>) {
    with_pending(core, |p| p.extend(ids));
    save_pending(core);
    let me = core.clone();
    tauri::async_runtime::spawn(async move { pump_pending(&me).await });
}

/* ---------- Downloading 'Up next' ahead (since 3.5.6, setting qDlOn; off by default) ---------- */
// The first qDlN episodes of 'Up next' are downloaded by themselves, so that they play without a connection; with qDlWifi only over a
// connection that is not metered (else they wait - checked every minute and whenever 'Up next' changes). Played ones are deleted by the
// usual rules (autoDeleteDl / autoDeleteDays). An episode is fetched ahead only once per run of the program: one whose download the user
// deleted is not fetched again at once. Live broadcasts and local files are left out.

/// Episodes this run of the program already fetched ahead
static PREFETCHED: std::sync::Mutex<BTreeSet<i64>> = std::sync::Mutex::new(BTreeSet::new());

/// Downloads the first episodes of 'Up next' ahead if the setting is on and the connection allows it
pub async fn queue_prefetch(core: &Arc<Core>) {
    let (on, n, wifi) = {
        let s = core.set();
        (s.b("qDlOn"), s.i("qDlN").clamp(1, 10), s.b("qDlWifi"))
    };
    if !on || (wifi && crate::netkind::connection_kind().await == "metered") {
        return;
    }
    let ids: Vec<i64> = core
        .db
        .read(move |c| {
            let list = rows(
                c,
                "SELECT e.id, e.dl_state FROM queue q JOIN episodes e ON e.id = q.episode_id JOIN shows s ON s.id = e.show_id
                 WHERE s.feed_url NOT LIKE 'local:%' ORDER BY q.ord LIMIT ?",
                [n],
            )?;
            Ok(list.iter().filter(|r| db::s(r, "dl_state").is_empty()).map(|r| db::i(r, "id")).collect())
        })
        .await
        .unwrap_or_default();
    let fresh: Vec<i64> = {
        let mut done = lock(&PREFETCHED);
        ids.into_iter().filter(|id| done.insert(*id)).collect()
    };
    for id in fresh {
        start(core, id).await;
    }
}

/// Starts the waiting automatic downloads if nothing blocks them
pub async fn pump_pending(core: &Arc<Core>) {
    if pending_count(core) == 0 || core.dl.pumping.swap(true, Ordering::SeqCst) {
        return;
    }
    if auto_dl_block(core).await.is_empty() {
        let ids: Vec<i64> = with_pending(core, std::mem::take).into_iter().collect();
        save_pending(core);
        for id in ids {
            start(core, id).await;
        }
    }
    core.dl.pumping.store(false, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::folder_name;

    #[test]
    fn folder_names() {
        assert_eq!(folder_name("A: B"), "A B");
        assert_eq!(folder_name("A:B"), "A B");
        assert_eq!(folder_name("News?"), "News");
        assert_eq!(folder_name("Tales / Part 2"), "Tales Part 2");
        assert_eq!(folder_name(".hidden"), "hidden");
        assert_eq!(folder_name("CON"), "CON_");
        assert_eq!(folder_name("???"), "Podcast");
    }
}
