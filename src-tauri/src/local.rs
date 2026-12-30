//! Local audio files and audio books (since 3.5.3).
//!
//! A folder on this computer becomes a podcast of its own: its feed address is 'local:' followed by the path of the folder, its
//! episodes are the audio files in it (also in sub folders, in the natural order of their paths: "Part 2" before "Part 10"). Each episode
//! is marked as downloaded with the file itself as its download (dl_path), so everything that works with downloads works with them as
//! well: playback through the media server, chapters, bookmarks, clips, transcripts made on this device, 'Up next', playlists.
//!
//! - Choosing a folder: a folder with audio files directly in it becomes one podcast (with all its sub folders). A folder without audio
//!   files of its own - e.g. a folder 'Audio books' with one sub folder per book - becomes one podcast per sub folder that has audio
//!   files; sub folders that are only the discs of one book (CD 1, CD 2, Disc 1, Part 1, ...) stay together.
//! - Names: the album tag if all files that have one agree, else the name of the folder; the author from the album artist or artist tag.
//!   Episode titles from the title tag, else the file name. The cover: a picture file in the folder (cover, folder, front; .jpg/.png),
//!   else the first picture embedded in a file. It goes into the cover cache (media.rs) under an address 'local-art:...' that is only
//!   ever served from there.
//! - 'Refresh' reads the folder again: new files are added, files that are gone are removed with their episode; known files are not read
//!   again (same size). A folder that is gone counts as an update error (the episodes stay).
//! - The files belong to the user: they are never deleted - not by 'Delete download', not by the download rules (see downloads.rs).
//!   Local podcasts are not synchronised to other devices, not exported to OPML and not shown in 'Latest episodes'; their episodes are
//!   listed in the order of the files (show page) and the next file follows when one ends (app.js).
//! - Chapters: MP3 files through their ID3 tag (extras.rs), M4B/M4A/MP4 files through their chapter list (Nero 'chpl' or the QuickTime
//!   chapter track) - see mp4_chapters below, which also serves downloaded episodes in these formats.
//!
//! Desktop only: Android and iOS offer no folder dialog that yields a path, and the tags are read with Symphonia (a desktop dependency).

use crate::core::{Core, now_ms};
use crate::db::{exec, rows};
use crate::feedparse::{Episode, Feed, Show};
use anyhow::{Result, bail};
use rusqlite::params;
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Start of the feed address of a local podcast
pub const PREFIX: &str = "local:";
/// File extensions that count as audio files
const AUDIO_EXT: &[&str] = &["mp3", "m4a", "m4b", "aac", "ogg", "oga", "opus", "flac", "wav"];
/// Limits: files per podcast, depth of sub folders, podcasts per chosen folder
const MAX_FILES: usize = 3000;
const MAX_DEPTH: usize = 6;
const MAX_BOOKS: usize = 300;

/// Is this the feed address of a local podcast?
pub fn is_local(url: &str) -> bool {
    url.starts_with(PREFIX)
}

/// The folder of a local podcast
pub fn folder_of(url: &str) -> Option<PathBuf> {
    url.strip_prefix(PREFIX).filter(|p| !p.is_empty()).map(PathBuf::from)
}

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn is_audio(p: &Path) -> bool {
    AUDIO_EXT.contains(&ext_of(p).as_str())
}

fn hidden(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

/// Natural order of names: runs of digits compare by their value ("Part 2" < "Part 10"), the rest without regard to case
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    n.push(c);
                    x.next();
                }
                let mut m = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    m.push(d);
                    y.next();
                }
                let (n2, m2) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                let o = n2.len().cmp(&m2.len()).then_with(|| n2.cmp(m2));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// The audio files in a folder and its sub folders (hidden ones left out), in natural order of their paths
pub fn audio_files(dir: &Path) -> Vec<PathBuf> {
    fn walk(d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(list) = std::fs::read_dir(d) else { return };
        for f in list.flatten() {
            if out.len() >= MAX_FILES {
                return;
            }
            let p = f.path();
            if hidden(&p) {
                continue;
            }
            if p.is_dir() {
                if depth < MAX_DEPTH {
                    walk(&p, depth + 1, out);
                }
            } else if is_audio(&p) {
                out.push(p);
            }
        }
    }
    let mut out = vec![];
    walk(dir, 0, &mut out);
    out.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    out
}

/// Does a folder have audio files directly in it?
fn has_own_audio(dir: &Path) -> bool {
    std::fs::read_dir(dir).map(|l| l.flatten().any(|f| f.path().is_file() && is_audio(&f.path()) && !hidden(&f.path()))).unwrap_or(false)
}

/// Is this the name of one disc or part of a book ('CD 1', 'Disc2', 'Disk 03', 'Part 1', 'Teil 2', 'Del 1', ...)?
fn is_disc_name(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    let word = n.trim_end_matches(|c: char| c.is_ascii_digit() || c.is_whitespace() || c == '-' || c == '_' || c == '.');
    word.len() < n.len() && ["cd", "disc", "disk", "part", "teil", "del", "deel", "partie", "parte", "część", "díl", "časť", "rhan"].contains(&word)
}

/// The podcasts a chosen folder becomes (see the top of this file)
pub fn books(dir: &Path) -> Vec<PathBuf> {
    if has_own_audio(dir) {
        return vec![dir.to_path_buf()];
    }
    let mut subs: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|l| l.flatten().map(|f| f.path()).filter(|p| p.is_dir() && !hidden(p)).collect())
        .unwrap_or_default();
    subs.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    let with_audio: Vec<PathBuf> = subs.into_iter().filter(|p| !audio_files(p).is_empty()).collect();
    if with_audio.is_empty() {
        return vec![];
    }
    if with_audio.iter().all(|p| p.file_name().is_some_and(|n| is_disc_name(&n.to_string_lossy()))) {
        return vec![dir.to_path_buf()];
    }
    with_audio.into_iter().take(MAX_BOOKS).collect()
}

/// What is read from an audio file
#[derive(Debug, Default, Clone)]
pub struct Info {
    pub title: String,
    pub album: String,
    pub artist: String,
    pub album_artist: String,
    /// Length in seconds (0 = unknown; the player then learns it)
    pub duration: f64,
    /// The first embedded picture (the front cover if marked)
    pub cover: Option<Vec<u8>>,
}

/// Reads the tags, the length and the cover of an audio file (Symphonia; MP4 lengths also from the file's own header)
#[cfg(desktop)]
pub fn probe(path: &Path, want_cover: bool) -> Info {
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
    use symphonia::core::meta::{MetadataOptions, StandardTag, StandardVisualKey};
    let mut info = Info::default();
    if matches!(ext_of(path).as_str(), "m4a" | "m4b" | "mp4" | "aac")
        && let Some(d) = mp4_duration(path)
    {
        info.duration = d;
    }
    let Ok(f) = std::fs::File::open(path) else { return info };
    let mss = MediaSourceStream::new(Box::new(f), MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    hint.with_extension(&ext_of(path));
    let Ok(mut r) = symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default()) else { return info };
    if info.duration <= 0.0
        && let Some(t) = r.default_track(TrackType::Audio)
        && let (Some(tb), Some(d)) = (t.time_base, t.duration)
        && let Some(x) = tb.calc_duration(d)
    {
        info.duration = x.as_secs_f64();
    }
    // (all revisions: pop() hands out the older ones, the last one stays in the log as current())
    let mut md = r.metadata();
    let mut revs = vec![];
    while let Some(rev) = md.pop() {
        revs.push(rev);
    }
    revs.extend(md.current().cloned());
    for rev in &revs {
        for tag in rev.media.tags.iter().chain(rev.per_track.iter().flat_map(|t| t.metadata.tags.iter())) {
            let set = |slot: &mut String, v: &str| {
                if slot.is_empty() {
                    *slot = v.trim().to_string();
                }
            };
            match &tag.std {
                Some(StandardTag::TrackTitle(v)) => set(&mut info.title, v),
                Some(StandardTag::Album(v)) => set(&mut info.album, v),
                Some(StandardTag::Artist(v)) => set(&mut info.artist, v),
                Some(StandardTag::AlbumArtist(v)) => set(&mut info.album_artist, v),
                _ => {}
            }
        }
        if want_cover && info.cover.is_none() {
            let vis = &rev.media.visuals;
            if let Some(v) = vis.iter().find(|v| v.usage == Some(StandardVisualKey::FrontCover)).or(vis.first()) {
                info.cover = Some(v.data.to_vec());
            }
        }
    }
    info
}

#[cfg(mobile)]
pub fn probe(path: &Path, _want_cover: bool) -> Info {
    Info { duration: mp4_duration(path).unwrap_or(0.0), ..Default::default() }
}

/// A picture file of the folder that is its cover
fn cover_file(dir: &Path) -> Option<PathBuf> {
    let list: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|f| f.path()).filter(|p| p.is_file()).collect();
    for name in ["cover", "folder", "front", "albumart", "poster"] {
        if let Some(p) = list.iter().find(|p| {
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            stem == name && matches!(ext_of(p).as_str(), "jpg" | "jpeg" | "png" | "webp")
        }) {
            return Some(p.clone());
        }
    }
    None
}

/// What is known of a file from the last reading: (size, length, title)
type Known = HashMap<String, (i64, i64, String)>;

/// The result of reading a folder: the feed for apply_feed, the files per guid, the cover (picture data and a key that changes with it)
pub struct Scan {
    pub feed: Feed,
    pub files: Vec<(String, PathBuf, i64)>,
    pub cover: Option<(String, Vec<u8>)>,
}

/// Reads a folder as a podcast. Files that are known with the same size are not read again (their length and title are kept).
pub fn scan(dir: &Path, known: &Known) -> Result<Scan> {
    if !dir.is_dir() {
        bail!("Folder not found: {}", dir.display());
    }
    let list = audio_files(dir);
    let mut eps = vec![];
    let mut files = vec![];
    let (mut albums, mut artists): (Vec<String>, Vec<String>) = (vec![], vec![]);
    let mut embedded: Option<Vec<u8>> = None;
    let folder_cover = cover_file(dir);
    for (k, p) in list.iter().enumerate() {
        let rel = p.strip_prefix(dir).unwrap_or(p).to_string_lossy().replace('\\', "/");
        let meta = std::fs::metadata(p).ok();
        let size = meta.as_ref().map_or(0, |m| m.len() as i64);
        let mtime = meta
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let (title, duration) = match known.get(&rel) {
            Some((s, d, t)) if *s == size && k > 0 => (t.clone(), *d),
            _ => {
                let info = probe(p, folder_cover.is_none() && embedded.is_none());
                if embedded.is_none() {
                    embedded = info.cover.clone();
                }
                if !info.album.is_empty() {
                    albums.push(info.album.clone());
                }
                let a = if info.album_artist.is_empty() { &info.artist } else { &info.album_artist };
                if !a.is_empty() {
                    artists.push(a.clone());
                }
                (if info.title.is_empty() { stem.clone() } else { info.title.clone() }, info.duration.round() as i64)
            }
        };
        let ext = ext_of(p);
        eps.push(Episode {
            guid: rel.clone(),
            title,
            pub_date: mtime,
            duration,
            url: format!("{PREFIX}{}", p.to_string_lossy()),
            mime: crate::downloads::mime_of(if ext == "m4b" { "m4a" } else { &ext }).unwrap_or("audio/mpeg").to_string(),
            len: size,
            episode_no: Some(k as i64 + 1),
            ep_type: "full".into(),
            ..Default::default()
        });
        files.push((rel, p.clone(), size));
    }
    if eps.is_empty() {
        bail!("No audio files in {}", dir.display());
    }
    // (a tag that all files having it agree on)
    let common = |v: &[String]| -> String { v.first().filter(|f| v.iter().all(|x| x == *f)).cloned().unwrap_or_default() };
    let folder_name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.to_string_lossy().into_owned());
    let album = common(&albums);
    let cover = match folder_cover.and_then(|p| std::fs::read(&p).ok()).or(embedded) {
        Some(data) => {
            let key = format!("local-art:{}-{}", crate::media::sha1_hex(&dir.to_string_lossy()), crate::media::sha1_hex(&format!("{}", data.len())));
            Some((key, data))
        }
        None => None,
    };
    let show = Show {
        title: if album.is_empty() { folder_name } else { album },
        author: common(&artists),
        image: cover.as_ref().map(|c| c.0.clone()),
        ..Default::default()
    };
    Ok(Scan { feed: Feed { show, episodes: eps, hash: String::new() }, files, cover })
}

/// Reads the folder of a local podcast and stores the result (subscribe = subscribe it, for a newly added folder). Returns the id of the
/// show.
async fn load(core: &Arc<Core>, dir: PathBuf, subscribe: bool) -> Result<i64> {
    let url = format!("{PREFIX}{}", dir.to_string_lossy());
    let u = url.clone();
    let known: Known = core
        .db
        .read(move |c| {
            Ok(rows(c, "SELECT e.guid, e.enc_len, e.duration, e.title FROM episodes e JOIN shows s ON s.id = e.show_id WHERE s.feed_url=?", [u])?
                .iter()
                .map(|r| (crate::db::s(r, "guid").to_string(), (crate::db::i(r, "enc_len"), crate::db::i(r, "duration"), crate::db::s(r, "title").to_string())))
                .collect())
        })
        .await?;
    let sc = tokio::task::spawn_blocking(move || scan(&dir, &known)).await??;
    if let Some((key, data)) = &sc.cover {
        let file = core.art_dir.join(format!("{}.jpg", crate::media::sha1_hex(key)));
        if !file.exists() {
            let data = data.clone();
            let small = tokio::task::spawn_blocking(move || crate::media::resize(&data).unwrap_or(data)).await?;
            let _ = tokio::fs::create_dir_all(&core.art_dir).await;
            tokio::fs::write(&file, small).await?;
        }
    }
    let Scan { feed, files, .. } = sc;
    core.db
        .write(move |c| {
            let (id, _) = crate::feeds::apply_feed(c, &url, &feed, None, None, subscribe)?;
            let now = now_ms();
            for (k, (guid, path, size)) in files.iter().enumerate() {
                exec(
                    c,
                    "UPDATE episodes SET dl_state='done', dl_path=?, dl_size=?, dl_at=COALESCE(dl_at, ?), enc_len=?, episode_no=?, audio_url=?
                     WHERE show_id=? AND guid=?",
                    params![path.to_string_lossy(), size, now, size, k as i64 + 1, format!("{PREFIX}{}", path.to_string_lossy()), id, guid],
                )?;
            }
            // files that are gone: their episodes go as well
            let guids = serde_json::to_string(&files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>())?;
            exec(c, "DELETE FROM local_tr WHERE episode_id IN (SELECT id FROM episodes WHERE show_id=? AND guid NOT IN (SELECT value FROM json_each(?)))", params![id, guids])?;
            exec(c, "DELETE FROM episodes WHERE show_id=? AND guid NOT IN (SELECT value FROM json_each(?))", params![id, guids])?;
            // (no automatic downloads, no notices of new episodes for local podcasts)
            exec(c, "UPDATE shows SET auto_download=0, notify=0 WHERE id=?", [id])?;
            Ok(id)
        })
        .await
}

/// Lets the user choose a folder and adds it (or its books, see `books`). Returns null (cancelled) or { added: [show ids], none: bool }.
pub async fn add_folder(core: &Arc<Core>) -> Result<Value> {
    let Some(dir) = crate::platform::pick_folder(core, "", None).await else { return Ok(Value::Null) };
    add_path(core, dir).await
}

pub async fn add_path(core: &Arc<Core>, dir: PathBuf) -> Result<Value> {
    let d = dir.clone();
    let list = tokio::task::spawn_blocking(move || books(&d)).await?;
    let mut added = vec![];
    for b in list {
        if let Ok(id) = load(core, b, true).await {
            added.push(id);
        }
    }
    if !added.is_empty() {
        core.data_changed("feeds");
    }
    Ok(json!({ "added": added, "none": added.is_empty() }))
}

/// 'Refresh' of a local podcast: reads its folder again (see feeds::refresh_show). New files are no 'new episodes' (no notices, no
/// automatic downloads or 'Up next').
pub async fn refresh(core: &Arc<Core>, url: &str) -> Result<(Vec<i64>, bool)> {
    let Some(dir) = folder_of(url) else { bail!("no folder") };
    if !dir.is_dir() {
        bail!("Folder not found: {}", dir.display());
    }
    load(core, dir, false).await?;
    Ok((vec![], false))
}

/* ---------- Chapters of MP4 files (M4B audio books, M4A) ---------- */

/// The boxes in `data`: (type, content)
fn boxes(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = vec![];
    let mut p = 0usize;
    while p + 8 <= data.len() {
        let mut size = u32::from_be_bytes(data[p..p + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = data[p + 4..p + 8].try_into().unwrap();
        let mut head = 8;
        if size == 1 && p + 16 <= data.len() {
            size = u64::from_be_bytes(data[p + 8..p + 16].try_into().unwrap()) as usize;
            head = 16;
        } else if size == 0 {
            size = data.len() - p;
        }
        if size < head || p + size > data.len() {
            break;
        }
        out.push((kind, &data[p + head..p + size]));
        p += size;
    }
    out
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).into_iter().find(|(k, _)| k == kind).map(|(_, d)| d)
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap()))
}

fn be64(d: &[u8], at: usize) -> Option<u64> {
    d.get(at..at + 8).map(|b| u64::from_be_bytes(b.try_into().unwrap()))
}

/// The content of the 'moov' box of an MP4 file (at most 64 MB), read without loading the media data
fn read_moov(f: &mut std::fs::File) -> Option<Vec<u8>> {
    let len = f.metadata().ok()?.len();
    let mut pos = 0u64;
    while pos + 8 <= len {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let mut size = u32::from_be_bytes(h[0..4].try_into().unwrap()) as u64;
        let mut head = 8u64;
        if size == 1 {
            f.read_exact(&mut h[8..16]).ok()?;
            size = u64::from_be_bytes(h[8..16].try_into().unwrap());
            head = 16;
        } else if size == 0 {
            size = len - pos;
        }
        if size < head {
            return None;
        }
        if &h[4..8] == b"moov" {
            let n = size - head;
            if n > 64 << 20 {
                return None;
            }
            let mut buf = vec![0u8; n as usize];
            f.read_exact(&mut buf).ok()?;
            return Some(buf);
        }
        pos += size;
    }
    None
}

/// Length of an MP4 file in seconds (from its movie header)
pub fn mp4_duration(path: &Path) -> Option<f64> {
    let moov = read_moov(&mut std::fs::File::open(path).ok()?)?;
    let mvhd = child(&moov, b"mvhd")?;
    let (scale, dur) = if mvhd.first() == Some(&1) { (be32(mvhd, 20)?, be64(mvhd, 24)?) } else { (be32(mvhd, 12)?, be32(mvhd, 16)? as u64) };
    (scale > 0 && dur > 0).then(|| dur as f64 / scale as f64)
}

/// Text of a chapter sample of the QuickTime chapter track: 16-bit length, then UTF-8 (or UTF-16 with byte order mark)
fn sample_text(b: &[u8]) -> String {
    let n = b.get(0..2).map_or(0, |x| u16::from_be_bytes([x[0], x[1]]) as usize);
    let t = b.get(2..(2 + n).min(b.len())).unwrap_or_default();
    if t.starts_with(&[0xFE, 0xFF]) {
        let u: Vec<u16> = t[2..].as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
        return String::from_utf16_lossy(&u);
    }
    String::from_utf8_lossy(t).into_owned()
}

/// The chapters of an MP4 file as (start in seconds, title): the QuickTime chapter track (a text track another track points to with
/// tref/chap - what iTunes and most audio book tools write), else the Nero chapter list (moov/udta/chpl). [] if there are none.
pub fn mp4_chapters(path: &Path) -> Vec<(f64, String)> {
    let Ok(mut f) = std::fs::File::open(path) else { return vec![] };
    let Some(moov) = read_moov(&mut f) else { return vec![] };
    let traks: Vec<&[u8]> = boxes(&moov).into_iter().filter(|(k, _)| k == b"trak").map(|(_, d)| d).collect();
    // ids of the chapter tracks
    let mut chap_ids = vec![];
    for t in &traks {
        if let Some(c) = child(t, b"tref").and_then(|r| child(r, b"chap")) {
            chap_ids.extend(c.as_chunks::<4>().0.iter().map(|x| u32::from_be_bytes(*x)));
        }
    }
    for t in &traks {
        let Some(tkhd) = child(t, b"tkhd") else { continue };
        let id = if tkhd.first() == Some(&1) { be32(tkhd, 20) } else { be32(tkhd, 12) };
        if !id.is_some_and(|id| chap_ids.contains(&id)) {
            continue;
        }
        let out = (|| -> Option<Vec<(f64, String)>> {
            let mdia = child(t, b"mdia")?;
            let mdhd = child(mdia, b"mdhd")?;
            let scale = if mdhd.first() == Some(&1) { be32(mdhd, 20)? } else { be32(mdhd, 12)? } as f64;
            let stbl = child(child(mdia, b"minf")?, b"stbl")?;
            // start times from the sample durations
            let stts = child(stbl, b"stts")?;
            let mut times = vec![];
            let mut t0 = 0u64;
            for k in 0..be32(stts, 4)? as usize {
                let (n, d) = (be32(stts, 8 + k * 8)?, be32(stts, 12 + k * 8)?);
                for _ in 0..n.min(10_000) {
                    times.push(t0);
                    t0 += d as u64;
                }
            }
            // sizes and places of the samples
            let stsz = child(stbl, b"stsz")?;
            let (fixed, count) = (be32(stsz, 4)?, be32(stsz, 8)? as usize);
            let sizes: Vec<u32> = (0..count.min(10_000)).map(|k| if fixed > 0 { Some(fixed) } else { be32(stsz, 12 + k * 4) }).collect::<Option<_>>()?;
            let chunks: Vec<u64> = if let Some(co) = child(stbl, b"stco") {
                (0..be32(co, 4)? as usize).map(|k| be32(co, 8 + k * 4).map(u64::from)).collect::<Option<_>>()?
            } else {
                let co = child(stbl, b"co64")?;
                (0..be32(co, 4)? as usize).map(|k| be64(co, 8 + k * 8)).collect::<Option<_>>()?
            };
            let stsc = child(stbl, b"stsc")?;
            let runs: Vec<(u32, u32)> = (0..be32(stsc, 4)? as usize).map(|k| Some((be32(stsc, 8 + k * 12)?, be32(stsc, 12 + k * 12)?))).collect::<Option<_>>()?;
            let mut places = vec![];
            let mut s = 0usize;
            for (ci, off) in chunks.iter().enumerate() {
                let per = runs.iter().rev().find(|r| r.0 as usize <= ci + 1).map_or(1, |r| r.1) as usize;
                let mut o = *off;
                for _ in 0..per {
                    let Some(&sz) = sizes.get(s) else { break };
                    places.push((o, sz));
                    o += sz as u64;
                    s += 1;
                }
            }
            let mut out = vec![];
            for (k, (o, sz)) in places.into_iter().enumerate().take(2000) {
                let mut b = vec![0u8; (sz as usize).min(4096)];
                f.seek(SeekFrom::Start(o)).ok()?;
                f.read_exact(&mut b).ok()?;
                out.push((*times.get(k)? as f64 / scale.max(1.0), sample_text(&b).trim().to_string()));
            }
            Some(out)
        })();
        if let Some(o) = out.filter(|o| !o.is_empty()) {
            return o;
        }
    }
    // Nero chapter list: version, flags, (version 1: 4 more bytes), count, then per chapter: start (100 ns), length of the title, title
    if let Some(chpl) = child(&moov, b"udta").and_then(|u| child(u, b"chpl")) {
        let mut p = if chpl.first().copied().unwrap_or(0) > 0 { 8 } else { 4 };
        let n = chpl.get(p).copied().unwrap_or(0) as usize;
        p += 1;
        let mut out = vec![];
        for _ in 0..n {
            let (Some(start), Some(&len)) = (be64(chpl, p), chpl.get(p + 8)) else { break };
            let title = chpl.get(p + 9..p + 9 + len as usize).map(|t| String::from_utf8_lossy(t).trim().to_string()).unwrap_or_default();
            out.push((start as f64 / 10_000_000.0, title));
            p += 9 + len as usize;
        }
        return out;
    }
    vec![]
}

/// Is the file of an episode an MP4 file that may have chapters?
pub fn is_mp4_file(path: &str) -> bool {
    matches!(ext_of(Path::new(path)).as_str(), "m4a" | "m4b" | "mp4" | "m4v" | "aac" | "mov")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["Part 10.mp3", "part 2.mp3", "Part 1.mp3", "Intro.mp3", "CD 1/01.mp3", "CD 1/2.mp3", "CD 2/01.mp3"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["CD 1/01.mp3", "CD 1/2.mp3", "CD 2/01.mp3", "Intro.mp3", "Part 1.mp3", "part 2.mp3", "Part 10.mp3"]);
        assert!(is_disc_name("CD 1") && is_disc_name("Disc02") && is_disc_name("Teil 3") && !is_disc_name("Chapter 1") && !is_disc_name("CD"));
    }

    /// Folders become podcasts: own files -> one; one sub folder per book -> one each; disc folders -> one
    #[test]
    fn folders_to_books() -> Result<()> {
        let root = std::env::temp_dir().join(format!("podcasts-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mk = |p: &str| {
            let f = root.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, b"x").unwrap();
        };
        mk("shelf/Book A/01.mp3");
        mk("shelf/Book A/02.mp3");
        mk("shelf/Book B/CD 1/1.m4b");
        mk("shelf/Book B/CD 2/1.m4b");
        mk("shelf/Notes/readme.txt");
        mk("shelf/.hidden/x.mp3");
        let names = |v: Vec<PathBuf>| v.iter().map(|p| p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/")).collect::<Vec<_>>();
        assert_eq!(names(books(&root.join("shelf"))), ["shelf/Book A", "shelf/Book B"]);
        assert_eq!(names(books(&root.join("shelf/Book B"))), ["shelf/Book B"]);
        assert_eq!(names(books(&root.join("shelf/Book A"))), ["shelf/Book A"]);
        assert!(books(&root.join("shelf/Notes")).is_empty());
        let sc = scan(&root.join("shelf/Book B"), &Known::new())?;
        assert_eq!(sc.feed.show.title, "Book B");
        assert_eq!(sc.feed.episodes.iter().map(|e| (e.guid.as_str(), e.episode_no)).collect::<Vec<_>>(), [("CD 1/1.m4b", Some(1)), ("CD 2/1.m4b", Some(2))]);
        assert_eq!(sc.feed.episodes[0].mime, "audio/mp4");
        assert!(scan(&root.join("shelf/Notes"), &Known::new()).is_err());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// Real files (made with ffmpeg; only with LOCAL_TEST_DIR set): an M4B book with a Nero list and a chapter track, an M4A file with
    /// only the chapter track, an MP3 file with tags and a cover
    #[test]
    fn real_files() {
        let Ok(d) = std::env::var("LOCAL_TEST_DIR") else { return };
        let d = PathBuf::from(d);
        for f in ["Book/book.m4b", "Book/nochpl.m4a"] {
            let c = mp4_chapters(&d.join(f));
            assert_eq!(c.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["Chapter One", "Zweites Kapitel"], "{f}");
            assert!((c[1].0 - 4.0).abs() < 0.05, "{f}: {c:?}");
            let i = probe(&d.join(f), true);
            assert!((i.duration - 12.58).abs() < 0.1, "{f}: {}", i.duration);
            assert_eq!((i.album.as_str(), i.artist.as_str()), ("My Book", "Ann Author"), "{f}");
        }
        let i = probe(&d.join("tagged.mp3"), true);
        assert_eq!((i.title.as_str(), i.album.as_str(), i.artist.as_str()), ("Track Ä", "Mixed", "Someone"));
        assert!((i.duration - 6.66).abs() < 0.1, "{}", i.duration);
        assert!(i.cover.is_some_and(|c| c.starts_with(&[0x89, b'P', b'N', b'G'])));
        let sc = scan(&d.join("Book"), &Known::new()).unwrap();
        assert_eq!((sc.feed.show.title.as_str(), sc.feed.show.author.as_str()), ("My Book", "Ann Author"));
    }

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(body);
        v
    }

    /// A made-up MP4 file with a Nero chapter list, and one with a QuickTime chapter track
    #[test]
    fn mp4_chapter_lists() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("podcasts-mp4-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        // Nero: version 1, flags, 4 bytes, count, entries
        let mut chpl = vec![1, 0, 0, 0, 0, 0, 0, 0, 2];
        for (t, s) in [(0u64, "Opening"), (615_000_000u64, "Ä second")] {
            chpl.extend_from_slice(&t.to_be_bytes());
            chpl.push(s.len() as u8);
            chpl.extend_from_slice(s.as_bytes());
        }
        let mut mvhd = vec![0u8; 20];
        mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&90_500u32.to_be_bytes());
        let moov = bx(b"moov", &[bx(b"mvhd", &mvhd), bx(b"udta", &bx(b"chpl", &chpl))].concat());
        let f1 = dir.join("nero.m4b");
        std::fs::write(&f1, [bx(b"ftyp", b"M4B \0\0\0\0"), bx(b"mdat", &[0; 32]), moov].concat())?;
        assert_eq!(mp4_chapters(&f1), [(0.0, "Opening".to_string()), (61.5, "Ä second".to_string())]);
        assert_eq!(mp4_duration(&f1), Some(90.5));
        // QuickTime: audio track 1 points to text track 2; two samples of 30 and 45 s (time scale 600) in one chunk
        let texts: Vec<u8> = [&[0u8, 5][..], b"Intro", &[0, 3], b"End"].concat();
        let ftyp = bx(b"ftyp", b"M4A \0\0\0\0");
        let mdat_off = (ftyp.len() + 8) as u32;
        let tkhd = |id: u32| {
            let mut v = vec![0u8; 16];
            v[12..16].copy_from_slice(&id.to_be_bytes());
            bx(b"tkhd", &v)
        };
        let mut mdhd = vec![0u8; 16];
        mdhd[12..16].copy_from_slice(&600u32.to_be_bytes());
        let stts = bx(b"stts", &[&[0u8; 4][..], &1u32.to_be_bytes(), &2u32.to_be_bytes(), &18_000u32.to_be_bytes()].concat());
        let stsz = bx(b"stsz", &[&[0u8; 4][..], &0u32.to_be_bytes(), &2u32.to_be_bytes(), &7u32.to_be_bytes(), &5u32.to_be_bytes()].concat());
        let stco = bx(b"stco", &[&[0u8; 4][..], &1u32.to_be_bytes(), &mdat_off.to_be_bytes()].concat());
        let stsc = bx(b"stsc", &[&[0u8; 4][..], &1u32.to_be_bytes(), &1u32.to_be_bytes(), &2u32.to_be_bytes(), &1u32.to_be_bytes()].concat());
        let text_trak = bx(b"trak", &[tkhd(2), bx(b"mdia", &[bx(b"mdhd", &mdhd), bx(b"minf", &bx(b"stbl", &[stts, stsz, stco, stsc].concat()))].concat())].concat());
        let audio_trak = bx(b"trak", &[tkhd(1), bx(b"tref", &bx(b"chap", &2u32.to_be_bytes()))].concat());
        let f2 = dir.join("qt.m4a");
        std::fs::write(&f2, [ftyp, bx(b"mdat", &texts), bx(b"moov", &[audio_trak, text_trak].concat())].concat())?;
        assert_eq!(mp4_chapters(&f2), [(0.0, "Intro".to_string()), (30.0, "End".to_string())]);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
