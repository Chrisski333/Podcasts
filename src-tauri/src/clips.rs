//! Own clips (since 3.5.2): a part of an episode, marked in the UI with a start and an end, saved as an audio file to pass on.
//!
//! - MP3 (most podcasts): the MPEG audio frames whose time lies within the part are copied unchanged - no new encoding, so no loss and
//!   the file is small. An ID3v2 tag with the title of the episode and the name of the podcast is put in front. The first frames of the
//!   part may refer to data of earlier frames (the 'bit reservoir' of MP3); players then start with a few milliseconds of silence. A
//!   leading Xing/Info frame (length information of the whole file) is left out, since it would be wrong for the part. This works on every
//!   platform. A file on the server is only loaded up to the end of the part.
//! - Other formats (AAC/M4A, Ogg, Opus, FLAC, WAV ...), desktop only: the file is decoded with Symphonia (as for the transcription, see
//!   whisper.rs) and the part is saved as a WAV file (16 bit, the sample rate of the file, at most two channels).
//!
//! The source is the downloaded file if there is one, else the file on the server (the chosen version of the episode, see alternates.rs).
//! A part may be at most 10 minutes long.

use crate::core::Core;
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::sync::Arc;

/// Longest part (seconds)
pub const MAX_LEN: f64 = 600.0;

/// An MPEG audio frame header: (length of the frame in bytes, samples per frame, sample rate, a key of version/layer/rate that must stay
/// the same from frame to frame). None if the four bytes are no valid header.
pub fn frame_header(h: &[u8]) -> Option<(usize, u32, u32, u32)> {
    if h.len() < 4 || h[0] != 0xFF || h[1] & 0xE0 != 0xE0 {
        return None;
    }
    let version = (h[1] >> 3) & 3; // 3 = MPEG 1, 2 = MPEG 2, 0 = MPEG 2.5
    let layer = (h[1] >> 1) & 3; // 1 = Layer III, 2 = Layer II, 3 = Layer I
    let (bi, si, pad) = ((h[2] >> 4) as usize, ((h[2] >> 2) & 3) as usize, ((h[2] >> 1) & 1) as usize);
    if version == 1 || layer == 0 || bi == 0 || bi == 15 || si == 3 {
        return None;
    }
    const V1: [[u32; 15]; 3] = [
        [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
        [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
        [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
    ];
    const V2L1: [u32; 15] = [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256];
    const V2L23: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let li = (3 - layer) as usize; // 0 = Layer I, 1 = Layer II, 2 = Layer III
    let kbps = if version == 3 { V1[li][bi] } else if li == 0 { V2L1[bi] } else { V2L23[bi] };
    let rate = [[11025, 12000, 8000], [0, 0, 0], [22050, 24000, 16000], [44100, 48000, 32000]][version as usize][si];
    let samples = match (li, version) {
        (0, _) => 384,
        (1, _) | (2, 3) => 1152,
        _ => 576,
    };
    let len = match li {
        0 => (12 * kbps as usize * 1000 / rate as usize + pad) * 4,
        _ => samples as usize / 8 * kbps as usize * 1000 / rate as usize + pad,
    };
    (len >= 4).then_some((len, samples, rate, ((h[1] as u32) << 8 | (h[2] as u32 & 0x0C)) & 0x1E0C))
}

/// Length of an ID3v2 tag at the start (0 if there is none)
fn id3_len(b: &[u8]) -> usize {
    if b.len() >= 10 && &b[..3] == b"ID3" {
        let size = b[6..10].iter().fold(0usize, |a, &x| (a << 7) | (x & 0x7F) as usize);
        10 + size + if b[5] & 0x10 != 0 { 10 } else { 0 }
    } else {
        0
    }
}

/// Is this frame a Xing/Info header (length information of a VBR file) instead of audio?
fn is_info_frame(frame: &[u8]) -> bool {
    let n = frame.len().min(48);
    frame[..n].windows(4).any(|w| w == b"Xing" || w == b"Info")
}

/// Walks through the frames of an MP3 file as far as the data go. Keeps its place, so that it can go on when more data arrived.
#[derive(Default)]
pub struct Mp3Scan {
    pos: usize,
    /// where the audio starts (after an ID3 tag)
    base: usize,
    started: bool,
    key: Option<u32>,
    /// time at `pos` (seconds)
    pub time: f64,
    /// the frames of the part: (offset, length)
    pub frames: Vec<(usize, usize)>,
    /// the file looks like MP3 (three frames in a row were found near its start)
    pub ok: bool,
}

/// How far after the start (or an ID3 tag) the first frame is searched (some files have filler bytes there)
const SEARCH: usize = 64 << 10;

impl Mp3Scan {
    /// Scans `buf` (the file from its start, possibly not complete) and collects the frames whose start lies in [start, end). Returns true
    /// once the end of the part was passed.
    pub fn scan(&mut self, buf: &[u8], start: f64, end: f64) -> bool {
        if !self.started {
            if buf.len() < 10 {
                return false;
            }
            self.base = id3_len(buf);
            self.pos = self.base;
            self.started = true;
        }
        while self.pos + 4 <= buf.len() {
            // (before the first frames were found, the search gives up after SEARCH bytes: the file is no MP3)
            if !self.ok && self.pos - self.base > SEARCH {
                return false;
            }
            let Some((len, samples, rate, key)) = frame_header(&buf[self.pos..]) else {
                self.pos += 1;
                continue;
            };
            if self.pos + len + 4 > buf.len() {
                return false; // more data needed (the next header is checked too)
            }
            // A false sync inside the data: the next frame must follow with the same kind
            let next = frame_header(&buf[self.pos + len..]);
            if self.key.is_some_and(|k| k != key) || next.is_none_or(|n| n.3 != key) {
                self.pos += 1;
                continue;
            }
            let first = !self.ok;
            if first {
                // (a third frame too, before the file counts as MP3)
                let n2 = next.map_or(0, |n| n.0);
                if self.pos + len + n2 + 4 > buf.len() {
                    return false;
                }
                if frame_header(&buf[self.pos + len + n2..]).is_none_or(|n| n.3 != key) {
                    self.pos += 1;
                    continue;
                }
                self.ok = true;
                self.key = Some(key);
            }
            let frame = &buf[self.pos..self.pos + len];
            if !(first && is_info_frame(frame)) {
                let dur = samples as f64 / rate as f64;
                // (frames that start within the part; a frame starting just before the start is taken when most of it lies inside)
                if self.time + dur / 2.0 >= start && self.time < end {
                    self.frames.push((self.pos, len));
                }
                self.time += dur;
            }
            self.pos += len;
            if self.time >= end {
                return true;
            }
        }
        false
    }
}

/// A small ID3v2.3 tag with a title (TIT2) and an artist (TPE1), texts in UTF-16
pub fn id3_tag(title: &str, artist: &str) -> Vec<u8> {
    let frame = |id: &[u8; 4], text: &str| {
        let mut body = vec![1u8, 0xFF, 0xFE];
        for u in text.encode_utf16() {
            body.extend_from_slice(&u.to_le_bytes());
        }
        let mut f = id.to_vec();
        f.extend_from_slice(&(body.len() as u32).to_be_bytes());
        f.extend_from_slice(&[0, 0]);
        f.extend(body);
        f
    };
    let mut frames = frame(b"TIT2", title);
    frames.extend(frame(b"TPE1", artist));
    let n = frames.len();
    let mut out = b"ID3\x03\x00\x00".to_vec();
    out.extend_from_slice(&[(n >> 21) as u8 & 0x7F, (n >> 14) as u8 & 0x7F, (n >> 7) as u8 & 0x7F, n as u8 & 0x7F]);
    out.extend(frames);
    out
}

/// The part of an MP3 file as a new MP3 file (None if the data are no MP3)
pub fn cut_mp3(buf: &[u8], start: f64, end: f64, title: &str, artist: &str) -> Option<Vec<u8>> {
    let mut s = Mp3Scan::default();
    s.scan(buf, start, end);
    if !s.ok || s.frames.is_empty() {
        return None;
    }
    let mut out = id3_tag(title, artist);
    for (o, l) in s.frames {
        out.extend_from_slice(&buf[o..o + l]);
    }
    Some(out)
}

/// A WAV file of 16-bit samples (interleaved)
pub fn wav(samples: &[i16], rate: u32, channels: u16) -> Vec<u8> {
    let data = samples.len() * 2;
    let mut b = Vec::with_capacity(44 + data);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
    b.extend_from_slice(&(channels * 2).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data as u32).to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

/// Decodes the part of an audio file (any format Symphonia reads) into a WAV file - desktop only
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn decode_to_wav(path: &std::path::Path, start: f64, end: f64) -> Result<Vec<u8>> {
    use symphonia::core::codecs::CodecParameters;
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
    use symphonia::core::meta::MetadataOptions;
    let mss = MediaSourceStream::new(Box::new(std::fs::File::open(path)?), MediaSourceStreamOptions::default());
    let mut reader = symphonia::default::get_probe().probe(&Hint::new(), mss, FormatOptions::default(), MetadataOptions::default())?;
    let track = reader.default_track(TrackType::Audio).ok_or_else(|| anyhow::anyhow!("format"))?.clone();
    let Some(CodecParameters::Audio(params)) = &track.codec_params else { bail!("format") };
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default())?;
    let (mut out, mut planes, mut t, mut rate, mut chans) = (Vec::<i16>::new(), Vec::<Vec<f32>>::new(), 0f64, 0u32, 0u16);
    while let Ok(Some(packet)) = reader.next_packet() {
        if packet.track_id != track.id {
            continue;
        }
        let block = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.into()),
        };
        let r = block.spec().rate();
        block.copy_to_vecs_planar::<f32>(&mut planes);
        let n = planes.first().map_or(0, Vec::len);
        if r == 0 || n == 0 {
            continue;
        }
        if rate == 0 {
            rate = r;
            chans = planes.len().clamp(1, 2) as u16;
        }
        for i in 0..n {
            let at = t + i as f64 / r as f64;
            if at >= start && at < end {
                for c in 0..chans as usize {
                    let v = planes.get(c).or(planes.first()).map_or(0.0, |p| p[i]);
                    out.push((v.clamp(-1.0, 1.0) * 32767.0) as i16);
                }
            }
        }
        t += n as f64 / r as f64;
        if t >= end {
            break;
        }
    }
    ensure!(!out.is_empty(), "empty");
    Ok(wav(&out, rate, chans))
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn decode_to_wav(_path: &std::path::Path, _start: f64, _end: f64) -> Result<Vec<u8>> {
    bail!("format")
}

/// A safe file name of a clip: 'Podcast - Episode (12-34).mp3'
pub fn file_name(show: &str, title: &str, start: f64, ext: &str) -> String {
    let clean = |s: &str| -> String {
        let s: String = s.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c }).collect();
        s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
    };
    let st = start.max(0.0) as i64;
    let at = if st >= 3600 { format!("{}-{:02}-{:02}", st / 3600, st / 60 % 60, st % 60) } else { format!("{}-{:02}", st / 60, st % 60) };
    let base = [clean(show), clean(title)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" - ");
    format!("{} ({at}).{ext}", if base.is_empty() { "Clip".to_string() } else { base })
}

/// Makes the clip of an episode and lets the user save it. Returns { name } (the saved file), null if the dialog was cancelled, or
/// { error: 'format' | 'load' | 'range' }.
pub async fn export(core: &Arc<Core>, id: i64, start: f64, end: f64) -> Result<Value> {
    use futures_util::StreamExt;
    let (start, end) = (start.max(0.0), end);
    if !(end > start + 0.2 && end - start <= MAX_LEN + 0.5) {
        return Ok(json!({ "error": "range" }));
    }
    let e = core
        .db
        .read(move |c| {
            crate::db::row(
                c,
                "SELECT e.title, s.title AS show, e.dl_state, e.dl_path, CASE WHEN e.media_url <> '' THEN e.media_url ELSE e.audio_url END AS url
                 FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.id=?",
                [id],
            )
        })
        .await?
        .ok_or_else(|| anyhow::anyhow!("missing"))?;
    let s = |k: &str| crate::db::s(&e, k).to_string();
    let (title, show) = (s("title"), s("show"));
    let local = Some(s("dl_path")).filter(|p| s("dl_state") == "done" && !p.is_empty() && std::path::Path::new(p).is_file());
    let tmp = core.data.join(format!("clip-{id}.tmp"));
    let path = match local {
        Some(p) => std::path::PathBuf::from(p),
        None => {
            // From the server: as MP3 only up to the end of the part; other formats completely (into a temporary file)
            let url = s("url");
            if !crate::feeds::is_web(&url) {
                return Ok(json!({ "error": "load" }));
            }
            let Ok(resp) = core.http.get(&url).send().await.and_then(|r| r.error_for_status()) else { return Ok(json!({ "error": "load" })) };
            let mut buf = Vec::new();
            let mut scan = Mp3Scan::default();
            let mut stream = resp.bytes_stream();
            let mut mp3_unknown = true;
            while let Some(chunk) = stream.next().await {
                let Ok(chunk) = chunk else { return Ok(json!({ "error": "load" })) };
                buf.extend_from_slice(&chunk);
                ensure!(buf.len() < 2 << 30, "too large");
                if mp3_unknown || scan.ok {
                    if scan.scan(&buf, start, end) {
                        break;
                    }
                    // (after 64 KB without MP3 frames the file is no MP3: load it completely)
                    if !scan.ok && buf.len() > 64 << 10 {
                        mp3_unknown = false;
                    }
                }
            }
            if scan.ok {
                let Some(data) = cut_mp3(&buf, start, end, &title, &show) else { return Ok(json!({ "error": "range" })) };
                return save(core, &show, &title, start, "mp3", data).await;
            }
            tokio::fs::write(&tmp, &buf).await?;
            tmp.clone()
        }
    };
    let (p2, t2, s2) = (path.clone(), title.clone(), show.clone());
    let res = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, &'static str)> {
        let buf = std::fs::read(&p2)?;
        if let Some(d) = cut_mp3(&buf, start, end, &t2, &s2) {
            return Ok((d, "mp3"));
        }
        Ok((decode_to_wav(&p2, start, end)?, "wav"))
    })
    .await?;
    let _ = tokio::fs::remove_file(&tmp).await;
    match res {
        Ok((data, ext)) => save(core, &show, &title, start, ext, data).await,
        Err(e) if e.to_string() == "empty" => Ok(json!({ "error": "range" })),
        Err(_) => Ok(json!({ "error": "format" })),
    }
}

async fn save(core: &Arc<Core>, show: &str, title: &str, start: f64, ext: &str, data: Vec<u8>) -> Result<Value> {
    let name = file_name(show, title, start, ext);
    let filter: (&str, &[&str]) = if ext == "mp3" { ("MP3", &["mp3"]) } else { ("WAV", &["wav"]) };
    Ok(match crate::platform::save_bytes(core, "", None, &name, filter, data, Some("Clips")).await? {
        Some(n) => json!({ "name": n }),
        None => Value::Null,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of `n` MPEG-1 Layer III frames (128 kbit/s, 44.1 kHz: 417 bytes, 26.1 ms each); the byte after the header is the number of
    /// the frame. With an ID3 tag and a leading Info frame.
    fn mp3(n: usize) -> Vec<u8> {
        let mut b = id3_tag("x", "y");
        let mut info = vec![0xFF, 0xFB, 0x90, 0x00];
        info.resize(417, 0);
        info[36..40].copy_from_slice(b"Info");
        b.extend(info);
        for i in 0..n {
            let mut f = vec![0xFF, 0xFB, 0x90, 0x00, i as u8];
            f.resize(417, 0x55);
            b.extend(f);
        }
        b
    }

    #[test]
    fn frame_headers() {
        assert_eq!(frame_header(&[0xFF, 0xFB, 0x90, 0x00]).map(|h| (h.0, h.1, h.2)), Some((417, 1152, 44100)));
        assert_eq!(frame_header(&[0xFF, 0xFB, 0x92, 0x00]).map(|h| h.0), Some(418), "padding");
        assert_eq!(frame_header(&[0xFF, 0xF3, 0x80, 0x00]).map(|h| (h.0, h.1, h.2)), Some((208, 576, 22050)), "MPEG 2, 64 kbit/s: 72 × 64000 / 22050");
        assert_eq!(frame_header(&[0xFF, 0xFB, 0xF0, 0x00]), None, "bad bitrate");
        assert_eq!(frame_header(&[0x00, 0xFB, 0x90, 0x00]), None);
    }

    #[test]
    fn cuts_frames() {
        let f = 1152.0 / 44100.0;
        let file = mp3(200);
        let out = cut_mp3(&file, 1.0, 2.0, "Title", "Show").unwrap();
        let tag = id3_tag("Title", "Show");
        assert!(out.starts_with(&tag));
        let frames = &out[tag.len()..];
        assert_eq!(frames.len() % 417, 0);
        let n = frames.len() / 417;
        assert!((n as f64 * f - 1.0).abs() < 2.0 * f, "about one second: {n} frames");
        // (the first frame copied is the one around 1 s; the Info frame does not count)
        assert_eq!(frames[4] as f64, (1.0 / f - 0.5).ceil());
        assert!(cut_mp3(b"RIFF....WAVEfmt nothing mp3 here at all", 0.0, 1.0, "", "").is_none());
        // (scanning in pieces, as while loading: stops after the end of the part)
        let mut s = Mp3Scan::default();
        let mut done = false;
        for end in (1000..file.len()).step_by(1000) {
            if s.scan(&file[..end], 1.0, 2.0) {
                done = true;
                assert!(end < file.len() / 2);
                break;
            }
        }
        assert!(done && s.ok && s.frames.len() == n);
    }

    #[test]
    fn wav_and_names() {
        let w = wav(&[0, 1, -1, 2], 8000, 2);
        assert_eq!((&w[..4], w.len(), u32::from_le_bytes(w[24..28].try_into().unwrap())), (&b"RIFF"[..], 52, 8000));
        assert_eq!(file_name("My: Pod", "Ep/1 ?", 754.4, "mp3"), "My Pod - Ep 1 (12-34).mp3");
        assert_eq!(file_name("", "", 3725.0, "wav"), "Clip (1-02-05).wav");
    }
}

/// With real files (CLIP_TEST_DIR = folder with cbr.mp3 and vbr.mp3, e.g. made by ffmpeg): writes the parts 2-5 s as cut-*.mp3 there
#[cfg(test)]
#[test]
fn real_files() {
    let Some(dir) = std::env::var_os("CLIP_TEST_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    for n in ["cbr", "vbr"] {
        let b = std::fs::read(dir.join(format!("{n}.mp3"))).unwrap();
        let out = cut_mp3(&b, 2.0, 5.0, "Ä title", "Show").unwrap();
        std::fs::write(dir.join(format!("cut-{n}.mp3")), out).unwrap();
    }
    let m4a = dir.join("aac.m4a");
    if m4a.is_file() {
        assert!(cut_mp3(&std::fs::read(&m4a).unwrap(), 2.0, 5.0, "", "").is_none(), "an M4A file is no MP3");
        std::fs::write(dir.join("cut-aac.wav"), decode_to_wav(&m4a, 2.0, 5.0).unwrap()).unwrap();
    }
}
