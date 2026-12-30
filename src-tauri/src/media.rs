//! Serving of covers and downloaded episodes to the UI.
//!
//! Covers: the custom protocol podcasts-art (podcasts-art://localhost/?u=<image address>; on Windows and Android the WebView reaches it as
//! http://podcasts-art.localhost/?u=...). Every cover is downloaded once, reduced to at most 480 pixels width, stored as JPEG in the cover
//! cache of the data folder and then served from there - so even a very large number of podcasts stays smooth and saves memory. Covers
//! of local podcasts ('local-art:...' addresses) are put into the cache by local.rs and only ever served from there.
//!
//! Downloaded episodes: a small HTTP server on the loopback interface (127.0.0.1, a random port, reachable only from this computer) with a
//! random secret in every address: http://127.0.0.1:<port>/<secret>/<episode id>. It answers Range requests (partial content), which the
//! media player of every WebView needs for seeking - custom protocols do not support this reliably on all systems (WKWebView on macOS
//! does not play media from them at all). The file path comes from the database, never from the address.
//!
//! Streaming through the media server (since 3.1.0): http://127.0.0.1:<port>/<secret>/s/<episode id> passes the episode's address from
//! the feed through (with the Range header of the player and the status, length and range of the answer). It is used
//!   - for episodes of private feeds (see auth.rs): the media element cannot send the login itself, the media server adds it;
//!   - while the sound processing (loudness, voices; see 'Sound' in app.js) is on: Web Audio only gets the samples of media that allow
//!     it (CORS) - the media server's answers do (Access-Control-Allow-Origin), most podcast hosts don't.
//!
//! Live broadcasts (since 3.3.1, <podcast:liveItem>): http://127.0.0.1:<port>/<secret>/l/<live item id> passes the stream of a live item
//! through in the same way, for the same two cases.
//!
//! Only episodes and live broadcasts known in the database can be requested, never arbitrary addresses.

use crate::core::{lock, now_ms, Core};
use crate::db::one;
use anyhow::Result;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::Semaphore;

/// Covers that are wider are reduced to this width
const ART_MAX_W: u32 = 480;
/// A cover that could not be loaded is not requested again for this long (broken addresses would otherwise cost a download attempt every
/// time a view shows them)
const ART_RETRY_MS: i64 = 3_600_000;

/// State of the cover cache
pub struct ArtCache {
    /// At most 4 covers are loaded at the same time
    limit: Semaphore,
    /// One lock per cache file, so that the same cover is never loaded twice at the same time
    inflight: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Covers that could not be loaded (address -> time)
    failed: Mutex<HashMap<String, i64>>,
    /// Port and secret of the media server (see the top of this file)
    pub media: Mutex<Option<(u16, String)>>,
}

impl Default for ArtCache {
    fn default() -> Self {
        ArtCache { limit: Semaphore::new(4), inflight: Default::default(), failed: Default::default(), media: Mutex::new(None) }
    }
}

/// SHA-1 as hex text (only used to build unique file names in the cover cache, not for security)
pub fn sha1_hex(s: &str) -> String {
    hex::encode(Sha1::digest(s.as_bytes()))
}

/// MIME type of an image by its first bytes
fn image_type(b: &[u8]) -> &'static str {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if b.starts_with(b"GIF8") {
        "image/gif"
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/jpeg"
    }
}

/// Reduces an image to at most ART_MAX_W pixels width and encodes it as JPEG (quality 82; transparent areas become white). Returns None if
/// the image is small enough already or cannot be decoded - then the original is stored.
pub fn resize(orig: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(orig).ok()?;
    if img.width() <= ART_MAX_W {
        return None;
    }
    let h = ((img.height() as f64 * ART_MAX_W as f64) / img.width() as f64).round().max(1.0) as u32;
    let small = img.resize_exact(ART_MAX_W, h, image::imageops::FilterType::Lanczos3).to_rgba8();
    // flatten onto white (JPEG has no transparency)
    let mut rgb = image::RgbImage::new(small.width(), small.height());
    for (x, y, p) in small.enumerate_pixels() {
        let a = p[3] as u32;
        let mix = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
        rgb.put_pixel(x, y, image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])]));
    }
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
    rgb.write_with_encoder(enc).ok()?;
    Some(out)
}

/// Makes sure the cover `url` exists as file in the cache (download, reduce, store atomically via .tmp + rename). Returns the file.
async fn ensure_art(core: &Arc<Core>, url: &str) -> Result<PathBuf> {
    let file = core.art_dir.join(format!("{}.jpg", sha1_hex(url)));
    if file.exists() {
        return Ok(file);
    }
    if let Some(t) = lock(&core.art.failed).get(url)
        && now_ms() - t < ART_RETRY_MS {
            anyhow::bail!("recently failed");
        }
    let key = file.to_string_lossy().into_owned();
    let m = lock(&core.art.inflight).entry(key.clone()).or_default().clone();
    let _guard = m.lock().await;
    if file.exists() {
        return Ok(file); // (loaded by the request that held the lock)
    }
    let res: Result<()> = async {
        let _permit = core.art.limit.acquire().await?;
        let r = tokio::time::timeout(std::time::Duration::from_secs(20), async {
            let res = core.http.get(url).send().await?;
            if !res.status().is_success() {
                anyhow::bail!("HTTP {}", res.status().as_u16());
            }
            Ok(res.bytes().await?.to_vec())
        })
        .await
        .map_err(|_| anyhow::anyhow!("Timeout"))??;
        let buf = tokio::task::spawn_blocking(move || resize(&r).unwrap_or(r)).await?;
        let tmp = file.with_extension("tmp");
        tokio::fs::write(&tmp, &buf).await?;
        tokio::fs::rename(&tmp, &file).await?;
        Ok(())
    }
    .await;
    lock(&core.art.inflight).remove(&key);
    match res {
        Ok(()) => {
            lock(&core.art.failed).remove(url);
            Ok(file)
        }
        Err(e) => {
            let mut f = lock(&core.art.failed);
            if f.len() > 2000 {
                f.clear();
            }
            f.insert(url.to_string(), now_ms());
            Err(e)
        }
    }
}

/// Answer of the protocol podcasts-art for the request address `uri` (only http/https images are loaded)
pub async fn art_response(core: &Arc<Core>, uri: &str) -> tauri::http::Response<Vec<u8>> {
    let err = |code: u16| tauri::http::Response::builder().status(code).body(Vec::new()).unwrap();
    let u = url::Url::parse(uri).ok().and_then(|x| x.query_pairs().find(|(k, _)| k == "u").map(|(_, v)| v.into_owned()));
    let Some(u) = u.filter(|u| crate::feeds::is_web(u) || u.starts_with("local-art:")) else { return err(400) };
    // (covers of local podcasts are put into the cache by local.rs and never loaded from anywhere)
    let found = if u.starts_with("local-art:") {
        let f = core.art_dir.join(format!("{}.jpg", sha1_hex(&u)));
        if f.exists() { Ok(f) } else { Err(anyhow::anyhow!("not found")) }
    } else {
        ensure_art(core, &u).await
    };
    match found {
        Ok(file) => match tokio::fs::read(&file).await {
            Ok(data) => tauri::http::Response::builder()
                .status(200)
                .header("Content-Type", image_type(&data))
                .header("Cache-Control", "public, max-age=31536000, immutable")
                .header("Access-Control-Allow-Origin", "*")
                .body(data)
                .unwrap(),
            Err(_) => err(404),
        },
        Err(_) => err(404),
    }
}

/* ---------- Media server ---------- */

/// Range of a 'Range: bytes=a-b' header for a file of `size` bytes: Ok(None) = the whole file, Ok(Some((start, end))) = the part (end
/// inclusive), Err = the range cannot be satisfied (answer 416)
// (the error carries no detail: every unsatisfiable range gets the same answer)
#[allow(clippy::result_unit_err)]
pub fn parse_range(h: Option<&str>, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(h) = h else { return Ok(None) };
    let Some(spec) = h.trim().strip_prefix("bytes=") else { return Ok(None) };
    let spec = spec.split(',').next().unwrap_or("").trim();
    let Some((a, b)) = spec.split_once('-') else { return Ok(None) };
    let (a, b) = (a.trim(), b.trim());
    let (mut start, mut end) = (a.parse::<u64>().unwrap_or(0), b.parse::<u64>().unwrap_or(size.saturating_sub(1)));
    if a.is_empty() && !b.is_empty() {
        // the last b bytes
        start = size.saturating_sub(b.parse::<u64>().unwrap_or(0));
        end = size.saturating_sub(1);
    }
    end = end.min(size.saturating_sub(1));
    if start >= size || end < start {
        return Err(());
    }
    Ok(Some((start, end)))
}

/// Starts the media server; returns its port and secret
pub async fn start_media_server(core: Arc<Core>) -> Result<(u16, String)> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let secret = hex::encode(rand::random::<[u8; 16]>());
    let s2 = secret.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else { continue };
            let (core, secret) = (core.clone(), s2.clone());
            tauri::async_runtime::spawn(async move {
                let _ = serve_conn(core, sock, &secret).await;
            });
        }
    });
    Ok((port, secret))
}

/// Answers the requests of one connection (keep-alive: several requests one after another; the media player often seeks with new
/// Range requests)
async fn serve_conn(core: Arc<Core>, mut sock: tokio::net::TcpStream, secret: &str) -> Result<()> {
    let mut buf = Vec::with_capacity(4096);
    loop {
        // read the request head
        let head_end = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i;
            }
            if buf.len() > 16384 {
                return Ok(());
            }
            let mut chunk = [0u8; 4096];
            let n = tokio::time::timeout(std::time::Duration::from_secs(120), sock.read(&mut chunk)).await??;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(&chunk[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
        buf.drain(..head_end + 4);
        let mut lines = head.split("\r\n");
        let first = lines.next().unwrap_or("");
        let mut parts = first.split_whitespace();
        let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let header = |name: &str| {
            head.split("\r\n").skip(1).find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()))
        };
        let range = header("range");
        // (the player of the WebView may ask before a request with CORS; the answer allows the Range header)
        if method == "OPTIONS" {
            sock.write_all(b"HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, HEAD\r\nAccess-Control-Allow-Headers: range\r\nContent-Length: 0\r\nConnection: keep-alive\r\n\r\n").await?;
            continue;
        }
        // /<secret>/<id>, /<secret>/s/<id> (streaming, see the top of this file) or /<secret>/l/<id> (a live stream, id of live_items)
        let mut seg = path.trim_start_matches('/').split('/');
        let ok_secret = seg.next() == Some(secret);
        let mut next = seg.next();
        let kind = match next {
            Some("s") => Some(Src::Episode),
            Some("l") => Some(Src::Live),
            _ => None,
        };
        if kind.is_some() {
            next = seg.next();
        }
        let id: Option<i64> = next.and_then(|x| x.split(['?', '.']).next()).and_then(|x| x.parse().ok());
        if let Some(kind) = kind {
            match (ok_secret, id) {
                (true, Some(id)) if method == "GET" || method == "HEAD" => {
                    if !proxy(&core, &mut sock, kind, id, range.as_deref(), method == "HEAD").await? {
                        return Ok(()); // (answer without a known length: the connection ends with it)
                    }
                    continue;
                }
                _ => {
                    sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
                    return Ok(());
                }
            }
        }
        let file = match (ok_secret, id) {
            (true, Some(id)) => core
                .db
                .read(move |c| one::<String, _>(c, "SELECT dl_path FROM episodes WHERE id=?", [id]))
                .await
                .ok()
                .flatten()
                .map(PathBuf::from)
                .filter(|p| p.is_file()),
            _ => None,
        };
        let Some(file) = file.filter(|_| method == "GET" || method == "HEAD") else {
            sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
            return Ok(());
        };
        send_file(&mut sock, &file, range.as_deref(), method == "HEAD").await?;
    }
}

/// Sends a file (or the requested part of it) as HTTP answer
async fn send_file(sock: &mut tokio::net::TcpStream, file: &Path, range: Option<&str>, head_only: bool) -> Result<()> {
    let mut f = tokio::fs::File::open(file).await?;
    let size = f.metadata().await?.len();
    let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mime = crate::downloads::mime_of(&ext).unwrap_or("application/octet-stream");
    let (status, start, end, extra) = match parse_range(range, size) {
        Err(()) => {
            let h = format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{size}\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 0\r\n\r\n");
            sock.write_all(h.as_bytes()).await?;
            return Ok(());
        }
        Ok(Some((s, e))) => ("206 Partial Content", s, e, format!("Content-Range: bytes {s}-{e}/{size}\r\n")),
        Ok(None) => ("200 OK", 0, size.saturating_sub(1), String::new()),
    };
    let len = if size == 0 { 0 } else { end - start + 1 };
    let h = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {len}\r\n{extra}Cache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\nConnection: keep-alive\r\n\r\n"
    );
    sock.write_all(h.as_bytes()).await?;
    if head_only || len == 0 {
        return Ok(());
    }
    f.seek(std::io::SeekFrom::Start(start)).await?;
    let mut part = f.take(len);
    tokio::io::copy(&mut part, sock).await?;
    Ok(())
}

/// Passes an episode's address from the feed through (see the top of this file). Returns whether the connection can stay open (false
/// if the length of the answer was not known and the end of the answer is the end of the connection).
/// What a streamed address belongs to: an episode (episodes.audio_url) or a live broadcast (live_items.url)
#[derive(Clone, Copy)]
enum Src {
    Episode,
    Live,
}

async fn proxy(core: &Arc<Core>, sock: &mut tokio::net::TcpStream, kind: Src, id: i64, range: Option<&str>, head_only: bool) -> Result<bool> {
    let sql = match kind {
        // (the file to play: another version of the file if one was chosen, see alternates.rs)
        Src::Episode => "SELECT CASE WHEN media_url <> '' THEN media_url ELSE audio_url END FROM episodes WHERE id=?",
        Src::Live => "SELECT url FROM live_items WHERE id=?",
    };
    let url = core.db.read(move |c| one::<String, _>(c, sql, [id])).await.ok().flatten().filter(|u| crate::feeds::is_web(u));
    let Some(url) = url else {
        sock.write_all(b"HTTP/1.1 404 Not Found\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 0\r\nConnection: keep-alive\r\n\r\n").await?;
        return Ok(true);
    };
    let mut req = if head_only { core.http.head(&url) } else { core.http.get(&url) };
    // (no compression: the byte ranges must refer to the file itself)
    req = req.header("Accept-Encoding", "identity");
    if let Some(r) = range {
        req = req.header("Range", r);
    }
    let login = match kind {
        Src::Episode => crate::auth::for_episode(core, id).await,
        Src::Live => crate::auth::for_live(core, id).await,
    };
    if let Some(((u, p), feed)) = login
        && crate::auth::may_send(&feed, &url, true)
    {
        req = req.basic_auth(u, Some(p));
    }
    let mut res = match req.send().await {
        Ok(r) => r,
        Err(_) => {
            sock.write_all(b"HTTP/1.1 502 Bad Gateway\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
            return Ok(false);
        }
    };
    let st = res.status();
    let hv = |k: &str| res.headers().get(k).and_then(|v| v.to_str().ok()).map(|v| v.replace(['\r', '\n'], ""));
    let len = hv("content-length");
    let mut h = format!("HTTP/1.1 {} {}\r\n", st.as_u16(), st.canonical_reason().unwrap_or(""));
    for k in ["content-type", "content-range", "accept-ranges", "content-length"] {
        if let Some(v) = hv(k) {
            h.push_str(&format!("{k}: {v}\r\n"));
        }
    }
    let keep = len.is_some() || head_only;
    h.push_str(&format!("Cache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\nConnection: {}\r\n\r\n", if keep { "keep-alive" } else { "close" }));
    sock.write_all(h.as_bytes()).await?;
    if head_only {
        return Ok(true);
    }
    while let Some(chunk) = res.chunk().await? {
        sock.write_all(&chunk).await?;
    }
    Ok(keep)
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn ranges() {
        assert_eq!(parse_range(None, 100), Ok(None));
        assert_eq!(parse_range(Some("bytes=0-"), 100), Ok(Some((0, 99))));
        assert_eq!(parse_range(Some("bytes=10-19"), 100), Ok(Some((10, 19))));
        assert_eq!(parse_range(Some("bytes=-10"), 100), Ok(Some((90, 99))));
        assert_eq!(parse_range(Some("bytes=50-500"), 100), Ok(Some((50, 99))));
        assert_eq!(parse_range(Some("bytes=100-"), 100), Err(()));
    }
}
