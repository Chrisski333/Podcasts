//! Transcripts made on this device (since 3.4.2): speech recognition with Whisper (whisper.cpp through the crate whisper-rs), for
//! episodes whose feed has no transcript. Nothing leaves the computer: the audio is read and recognised locally.
//!
//! - Models: the multilingual Whisper models 'tiny' (75 MB), 'base' (142 MB) and 'small' (466 MB) in the ggml format of whisper.cpp,
//!   downloaded on request from Hugging Face (the official copies of the whisper.cpp project) into the folder 'Whisper' of the program
//!   data, and checked against their SHA-256. The setting 'trModel' names the model in use.
//! - Jobs: episodes are transcribed one after another (a queue). The audio is the downloaded file, else the file of the episode (see
//!   alternates.rs) loaded into a temporary file first. It is decoded with Symphonia (MP3, AAC/M4A, Ogg Vorbis, FLAC, WAV, Matroska) to
//!   mono 16 kHz - the input of Whisper - in parts of about 10 minutes, each cut at the quietest moment of its last 10 seconds so that no
//!   word is split; so the memory needed stays small even for long episodes. Each part is recognised and its times shifted by the start
//!   of the part.
//! - Language: the setting 'trLang' - 'auto' (recognised by Whisper from the first part, then kept for the following parts), 'show' (the
//!   language of the podcast, if Whisper knows it) or a language code.
//! - Result: a transcript in the form of extras::transcript (timed, segments with start/end in seconds) with "local": true, stored in the
//!   table local_tr and put into the search index of the transcripts (trindex.rs). extras::load_transcript uses it when the feed offers no
//!   transcript.
//! - With the setting 'trAuto', finished downloads of episodes without a transcript are put into the queue by themselves.
//! - Events to the UI: 'tr:model' { name, received, total, state: 'loading'|'done'|'error'|'cancel' } while a model is downloaded, and
//!   'tr:job' { id, state: 'queued'|'loading'|'running'|'done'|'error'|'cancel', progress (0-100), error } for the jobs.
//! - Only on the desktop: on Android and iOS whisper.cpp is not built (it would take too long and drain the battery); `supported()` is
//!   false there and the UI hides the feature.

use crate::core::Core;
use crate::core::now_ms;
use crate::db::exec;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

/// The models offered: name, size in bytes, SHA-256 of the file (of the copies at Hugging Face, ggerganov/whisper.cpp)
pub const MODELS: [(&str, u64, &str); 3] = [
    ("tiny", 77_691_713, "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21"),
    ("base", 147_951_465, "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe"),
    ("small", 487_601_967, "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b"),
];

/// Address of a model file
fn model_url(name: &str) -> String {
    format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-{name}.bin")
}

/// Can this program make transcripts on this system? (not on Android/iOS; on x86-64 only with AVX2, FMA and F16C, see .cargo/config.toml)
pub fn supported() -> bool {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        false
    }
    #[cfg(all(not(any(target_os = "android", target_os = "ios")), target_arch = "x86_64"))]
    {
        std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") && std::arch::is_x86_feature_detected!("f16c")
    }
    #[cfg(all(not(any(target_os = "android", target_os = "ios")), not(target_arch = "x86_64")))]
    {
        true
    }
}

/// State of the transcription: the queue, the running job, the model being downloaded
#[derive(Default)]
struct State {
    /// Waiting episodes
    queue: VecDeque<i64>,
    /// The running job: episode, its progress (0-100) and phase ('loading' / 'running'), and the flag that cancels it
    current: Option<(i64, i64, &'static str, Arc<AtomicBool>)>,
    /// Does a worker task run?
    worker: bool,
    /// Model being downloaded and the flag that cancels it
    model_dl: Option<(String, Arc<AtomicBool>)>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));

fn st() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Is a transcript being made? (the computer is then kept awake, see platform::keep_awake)
pub fn busy() -> bool {
    st().current.is_some()
}

/// Folder of the models
fn model_dir(core: &Core) -> std::path::PathBuf {
    core.data.join("Whisper")
}

/// File of a model
fn model_file(core: &Core, name: &str) -> std::path::PathBuf {
    model_dir(core).join(format!("ggml-{name}.bin"))
}

/// Is the model downloaded completely?
fn installed(core: &Core, name: &str) -> bool {
    MODELS.iter().find(|m| m.0 == name).is_some_and(|m| std::fs::metadata(model_file(core, name)).is_ok_and(|md| md.len() == m.1))
}

/// Everything the settings and the episode views need: whether it is available, the models, the running and waiting jobs
pub fn status(core: &Arc<Core>) -> Value {
    let s = st();
    let models: Vec<Value> = MODELS.iter().map(|m| json!({ "name": m.0, "size": m.1, "installed": installed(core, m.0) })).collect();
    let mut jobs: Vec<Value> = Vec::new();
    if let Some((id, p, phase, _)) = &s.current {
        jobs.push(json!({ "id": id, "state": phase, "progress": p }));
    }
    jobs.extend(s.queue.iter().map(|id| json!({ "id": id, "state": "queued", "progress": 0 })));
    json!({
        "supported": supported(),
        "models": models,
        "model": core.set().s("trModel"),
        "downloading": s.model_dl.as_ref().map(|m| m.0.clone()),
        "jobs": jobs,
    })
}

/* ---------- Models ---------- */

/// Downloads a model (in the background; progress as 'tr:model' events). When it is complete and correct it becomes the model in use.
pub fn get_model(core: &Arc<Core>, name: &str) -> bool {
    let Some(&(name, size, sha)) = MODELS.iter().find(|m| m.0 == name) else { return false };
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut s = st();
        if s.model_dl.is_some() {
            return false;
        }
        s.model_dl = Some((name.to_string(), cancel.clone()));
    }
    let core = core.clone();
    tauri::async_runtime::spawn(async move {
        let res = load_model(&core, name, size, sha, &cancel).await;
        st().model_dl = None;
        let state = match &res {
            Ok(()) => "done",
            Err(_) if cancel.load(Ordering::SeqCst) => "cancel",
            Err(_) => "error",
        };
        if res.is_ok() {
            core.set_settings(&json!({ "trModel": name }), None);
        }
        core.emit("tr:model", json!({ "name": name, "state": state, "error": res.err().map(|e| e.to_string()) }));
    });
    true
}

/// Loads a model file into a temporary file, checks its size and SHA-256 and moves it into place
async fn load_model(core: &Arc<Core>, name: &str, size: u64, sha: &str, cancel: &AtomicBool) -> anyhow::Result<()> {
    use futures_util::StreamExt;
    use sha2::Digest;
    use tokio::io::AsyncWriteExt;
    let dir = model_dir(core);
    tokio::fs::create_dir_all(&dir).await?;
    let part = dir.join(format!("ggml-{name}.part"));
    let res: anyhow::Result<()> = async {
        let resp = core.http.get(model_url(name)).send().await?.error_for_status()?;
        let mut file = tokio::fs::File::create(&part).await?;
        let mut hash = sha2::Sha256::new();
        let (mut got, mut last) = (0u64, 0u64);
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            anyhow::ensure!(!cancel.load(Ordering::SeqCst), "cancelled");
            let chunk = chunk?;
            got += chunk.len() as u64;
            anyhow::ensure!(got <= size, "too large");
            hash.update(&chunk);
            file.write_all(&chunk).await?;
            // (a progress event every 1 MB)
            if got - last >= 1 << 20 {
                last = got;
                core.emit("tr:model", json!({ "name": name, "state": "loading", "received": got, "total": size }));
            }
        }
        file.flush().await?;
        drop(file);
        anyhow::ensure!(got == size, "incomplete");
        anyhow::ensure!(hex::encode(hash.finalize()) == sha, "checksum");
        tokio::fs::rename(&part, model_file(core, name)).await?;
        Ok(())
    }
    .await;
    if res.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    res
}

/// Cancels the download of a model
pub fn cancel_model() {
    if let Some((_, c)) = &st().model_dl {
        c.store(true, Ordering::SeqCst);
    }
}

/// Deletes a model; if it was the one in use, another downloaded one (or none) takes its place
pub fn delete_model(core: &Arc<Core>, name: &str) {
    if !MODELS.iter().any(|m| m.0 == name) {
        return;
    }
    let _ = std::fs::remove_file(model_file(core, name));
    if core.set().s("trModel") == name {
        let other = MODELS.iter().map(|m| m.0).find(|m| installed(core, m)).unwrap_or("");
        core.set_settings(&json!({ "trModel": other }), None);
    }
}

/* ---------- Jobs ---------- */

/// Puts an episode into the queue (if a model is ready and it is not waiting or running already) and starts the worker if needed
pub fn start(core: &Arc<Core>, id: i64) -> bool {
    let model = core.set().s("trModel");
    if !supported() || model.is_empty() || !installed(core, &model) {
        return false;
    }
    let run = {
        let mut s = st();
        if s.queue.contains(&id) || s.current.as_ref().is_some_and(|c| c.0 == id) {
            return true;
        }
        s.queue.push_back(id);
        !std::mem::replace(&mut s.worker, true)
    };
    core.emit("tr:job", json!({ "id": id, "state": "queued", "progress": 0 }));
    if run {
        let core = core.clone();
        tauri::async_runtime::spawn(async move { worker(&core).await });
    }
    true
}

/// Cancels a waiting or running job
pub fn cancel(core: &Arc<Core>, id: i64) {
    let mut s = st();
    if let Some(p) = s.queue.iter().position(|x| *x == id) {
        s.queue.remove(p);
        drop(s);
        core.emit("tr:job", json!({ "id": id, "state": "cancel" }));
    } else if let Some((cur, _, _, flag)) = &s.current
        && *cur == id
    {
        flag.store(true, Ordering::SeqCst);
    }
}

/// Deletes the transcript made on this device of an episode (also from the search index)
pub async fn delete(core: &Arc<Core>, id: i64) -> anyhow::Result<()> {
    core.db
        .write(move |c| {
            exec(c, "DELETE FROM local_tr WHERE episode_id=?", [id])?;
            exec(c, "DELETE FROM tr_fts WHERE ep_id=?", [id])?;
            exec(c, "DELETE FROM tr_indexed WHERE ep_id=?", [id])?;
            Ok(())
        })
        .await
}

/// The transcript made on this device of an episode (Null if none)
pub async fn local(core: &Arc<Core>, id: i64) -> Value {
    core.db
        .read(move |c| crate::db::one::<String, _>(c, "SELECT data FROM local_tr WHERE episode_id=?", [id]))
        .await
        .ok()
        .flatten()
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or(Value::Null)
}

/// After a finished download: with 'trAuto', an episode without any transcript goes into the queue
pub async fn after_download(core: &Arc<Core>, id: i64) {
    if !core.set().b("trAuto") || !supported() {
        return;
    }
    let none = core
        .db
        .read(move |c| {
            crate::db::one::<i64, _>(
                c,
                "SELECT 1 FROM episodes e WHERE e.id=? AND (e.transcripts IS NULL OR e.transcripts IN ('', '[]'))
                   AND NOT EXISTS(SELECT 1 FROM local_tr WHERE episode_id=e.id)",
                [id],
            )
        })
        .await
        .ok()
        .flatten()
        .is_some();
    if none {
        start(core, id);
    }
}

/// Works through the queue, one job after another
async fn worker(core: &Arc<Core>) {
    loop {
        let (id, flag) = {
            let mut s = st();
            let Some(id) = s.queue.pop_front() else {
                s.worker = false;
                return;
            };
            let flag = Arc::new(AtomicBool::new(false));
            s.current = Some((id, 0, "loading", flag.clone()));
            (id, flag)
        };
        core.emit("tr:job", json!({ "id": id, "state": "loading", "progress": 0 }));
        let res = job(core, id, &flag).await;
        st().current = None;
        let ev = match res {
            Ok(()) => json!({ "id": id, "state": "done", "progress": 100 }),
            Err(_) if flag.load(Ordering::SeqCst) => json!({ "id": id, "state": "cancel" }),
            Err(e) => json!({ "id": id, "state": "error", "error": e.to_string() }),
        };
        core.emit("tr:job", ev);
        crate::platform::keep_awake(core);
    }
}

/// Sets the progress of the running job and tells the UI (at most once per percent)
fn progress(core: &Core, id: i64, phase: &'static str, p: i64) {
    let changed = {
        let mut s = st();
        match &mut s.current {
            Some(c) if c.0 == id && (c.1 != p || c.2 != phase) => {
                c.1 = p;
                c.2 = phase;
                true
            }
            _ => false,
        }
    };
    if changed {
        core.emit("tr:job", json!({ "id": id, "state": phase, "progress": p }));
    }
}

/// One job: gets the audio, recognises it and stores the transcript
async fn job(core: &Arc<Core>, id: i64, flag: &Arc<AtomicBool>) -> anyhow::Result<()> {
    let e = core
        .db
        .read(move |c| {
            crate::db::row(
                c,
                "SELECT e.dl_state, e.dl_path, e.duration, CASE WHEN e.media_url <> '' THEN e.media_url ELSE e.audio_url END AS url,
                   s.language FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.id=?",
                [id],
            )
        })
        .await?
        .ok_or_else(|| anyhow::anyhow!("missing"))?;
    let model = core.set().s("trModel");
    let lang = match core.set().s("trLang").as_str() {
        "auto" => String::new(),
        "show" => crate::db::s(&e, "language").to_string(),
        l => l.to_string(),
    };
    // The audio: the downloaded file, else a temporary copy of the file on the server
    let local = Some(crate::db::s(&e, "dl_path").to_string())
        .filter(|p| crate::db::s(&e, "dl_state") == "done" && !p.is_empty() && std::path::Path::new(p).is_file());
    let tmp = model_dir(core).join(format!("audio-{id}.tmp"));
    let path = match local {
        Some(p) => std::path::PathBuf::from(p),
        None => {
            let r = load_audio(core, id, crate::db::s(&e, "url"), &tmp, flag).await;
            if r.is_err() {
                let _ = tokio::fs::remove_file(&tmp).await;
            }
            r?;
            tmp.clone()
        }
    };
    crate::platform::keep_awake(core);
    let (model_path, duration, flag2, core2) = (model_file(core, &model), crate::db::i(&e, "duration"), flag.clone(), core.clone());
    let res = tokio::task::spawn_blocking(move || {
        engine::transcribe(&path, &model_path, &lang, duration, &flag2, Arc::new(move |p| progress(&core2, id, "running", p)))
    })
    .await;
    let _ = tokio::fs::remove_file(&tmp).await;
    let (segments, lang) = res??;
    anyhow::ensure!(!flag.load(Ordering::SeqCst), "cancelled");
    anyhow::ensure!(!segments.is_empty(), "no speech");
    let tr = json!({ "timed": true, "repaired": false, "lang": lang, "local": true, "model": model, "segments": segments });
    let data = tr.to_string();
    core.db
        .write(move |c| {
            exec(
                c,
                "INSERT OR REPLACE INTO local_tr(episode_id, data, model, lang, created_at) VALUES(?,?,?,?,?)",
                rusqlite::params![id, data, model, lang, now_ms()],
            )?;
            // (the search index: replaced, also if the episode was marked as without transcript before)
            exec(c, "DELETE FROM tr_indexed WHERE ep_id=?", [id])?;
            crate::trindex::store_sync(c, id, &tr)?;
            exec(c, "INSERT OR REPLACE INTO tr_indexed(ep_id, ok, at) VALUES(?, 1, ?)", rusqlite::params![id, now_ms()])?;
            Ok(())
        })
        .await?;
    core.data_changed("transcripts");
    Ok(())
}

/// Loads the file of an episode into a temporary file (progress 0-100 in the phase 'loading')
async fn load_audio(core: &Arc<Core>, id: i64, url: &str, tmp: &std::path::Path, flag: &AtomicBool) -> anyhow::Result<()> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    anyhow::ensure!(crate::feeds::is_web(url), "no file");
    tokio::fs::create_dir_all(model_dir(core)).await?;
    let resp = core.http.get(url).send().await?.error_for_status()?;
    let total = resp.content_length().unwrap_or(0);
    let mut file = tokio::fs::File::create(tmp).await?;
    let mut got = 0u64;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        anyhow::ensure!(!flag.load(Ordering::SeqCst), "cancelled");
        let chunk = chunk?;
        got += chunk.len() as u64;
        // (at most 2 GB)
        anyhow::ensure!(got < 2 << 30, "too large");
        file.write_all(&chunk).await?;
        if let Some(p) = (got * 100).checked_div(total) {
            progress(core, id, "loading", p.min(100) as i64);
        }
    }
    file.flush().await?;
    Ok(())
}

/// The work itself (decoding and recognition); a stand-in on Android and iOS
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod engine {
    use super::Ordering;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use symphonia::core::codecs::CodecParameters;
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
    use symphonia::core::meta::MetadataOptions;
    use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

    /// Sample rate of the input of Whisper
    const RATE: usize = 16_000;
    /// Length of a part (10 minutes) and of the end of it searched for a quiet moment (10 seconds)
    const PART: usize = 600 * RATE;
    const TAIL: usize = 10 * RATE;

    /// Mixes a decoded block down to mono and converts it to 16 kHz (linear interpolation; `pos` = position in the input carried from
    /// block to block, so that the steps fit together)
    pub(super) fn resample(planes: &[Vec<f32>], rate: u32, pos: &mut f64, last: &mut f32, out: &mut Vec<f32>) {
        let n = planes.first().map_or(0, Vec::len);
        if n == 0 || rate == 0 {
            return;
        }
        let ch = planes.len() as f32;
        let mono: Vec<f32> = (0..n).map(|i| planes.iter().map(|p| p[i]).sum::<f32>() / ch).collect();
        let step = rate as f64 / RATE as f64;
        // (pos is relative to the start of this block; -1 < pos < 0 means between the last sample of the previous block and the first)
        while *pos < (n - 1) as f64 {
            let (i, f) = (pos.floor(), *pos - pos.floor());
            let a = if i < 0.0 { *last } else { mono[i as usize] };
            let b = mono[(i + 1.0) as usize];
            out.push(a + (b - a) * f as f32);
            *pos += step;
        }
        *pos -= n as f64;
        *last = mono[n - 1];
    }

    /// Where to cut a part: the start of the quietest half second in its last TAIL samples
    pub(super) fn cut_point(buf: &[f32]) -> usize {
        if buf.len() <= TAIL {
            return buf.len();
        }
        let win = RATE / 2;
        let from = buf.len() - TAIL;
        let mut best = (f32::MAX, buf.len());
        let mut i = from;
        while i + win <= buf.len() {
            let e: f32 = buf[i..i + win].iter().map(|x| x * x).sum();
            if e < best.0 {
                best = (e, i + win / 2);
            }
            i += win / 4;
        }
        best.1
    }

    /// Recognises the speech of an audio file. `lang` = language code ('' = recognised), `duration` = length in seconds from the feed
    /// (for the progress, if the file does not tell it). Returns the segments [{ start, end, speaker, text }] and the language.
    pub fn transcribe(
        path: &std::path::Path,
        model: &std::path::Path,
        lang: &str,
        duration: i64,
        cancel: &Arc<AtomicBool>,
        progress: Arc<dyn Fn(i64) + Send + Sync>,
    ) -> anyhow::Result<(Vec<Value>, String)> {
        let ctx = WhisperContext::new_with_params(model, WhisperContextParameters::default())
            .map_err(|e| anyhow::anyhow!("model: {e}"))?;
        let mut state = ctx.create_state().map_err(|e| anyhow::anyhow!("model: {e}"))?;
        // A language Whisper does not know (e.g. from a feed) counts as 'recognise it'
        let mut lang: String = if !lang.is_empty() && whisper_rs::get_lang_id(lang).is_some() { lang.to_string() } else { String::new() };
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(1).clamp(1, 8) as i32;

        // The file
        let file = std::fs::File::open(path)?;
        let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let mut reader = symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())?;
        let track = reader.default_track(TrackType::Audio).ok_or_else(|| anyhow::anyhow!("no audio"))?.clone();
        let Some(CodecParameters::Audio(params)) = &track.codec_params else { anyhow::bail!("no audio") };
        let mut decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default())?;
        // Length in samples of 16 kHz (for the progress)
        let total = match (track.num_frames, params.sample_rate) {
            (Some(n), Some(r)) if r > 0 => n as f64 / r as f64,
            _ => duration.max(1) as f64,
        } * RATE as f64;

        let mut segments: Vec<Value> = Vec::new();
        let (mut buf, mut done_samples) = (Vec::<f32>::with_capacity(PART + RATE), 0usize);
        let (mut pos, mut last, mut planes) = (0f64, 0f32, Vec::<Vec<f32>>::new());
        let mut end = false;
        while !end {
            // Decode until a part is full (or the file ends)
            while buf.len() < PART {
                anyhow::ensure!(!cancel.load(Ordering::SeqCst), "cancelled");
                let packet = match reader.next_packet() {
                    Ok(Some(p)) => p,
                    Ok(None) => {
                        end = true;
                        break;
                    }
                    // (a damaged end of a file: what was read is used)
                    Err(_) => {
                        end = true;
                        break;
                    }
                };
                if packet.track_id != track.id {
                    continue;
                }
                match decoder.decode(&packet) {
                    Ok(block) => {
                        let rate = block.spec().rate();
                        block.copy_to_vecs_planar::<f32>(&mut planes);
                        resample(&planes, rate, &mut pos, &mut last, &mut buf);
                    }
                    // (a damaged packet is skipped)
                    Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
                    Err(e) => return Err(e.into()),
                }
            }
            // Cut the part at a quiet moment; the rest starts the next part
            let cut = if end { buf.len() } else { cut_point(&buf) };
            let rest = buf.split_off(cut);
            if buf.len() >= RATE / 2 {
                let offset = done_samples as f64 / RATE as f64;
                let base = done_samples as f64 / total;
                let share = buf.len() as f64 / total;
                let pr = progress.clone();
                let (lang_now, segs) = recognise(&mut state, &buf, &lang, threads, cancel, move |p| {
                    pr(((base + share * p as f64 / 100.0) * 100.0).clamp(0.0, 99.0) as i64)
                })?;
                anyhow::ensure!(!cancel.load(Ordering::SeqCst), "cancelled");
                // (the language recognised in the first part is kept for the others)
                if lang.is_empty() {
                    lang = lang_now;
                }
                for (s, e, t) in segs {
                    segments.push(json!({ "start": round2(offset + s), "end": round2(offset + e), "speaker": "", "text": t }));
                }
            }
            done_samples += buf.len();
            progress((done_samples as f64 / total * 100.0).clamp(0.0, 99.0) as i64);
            buf = rest;
            buf.reserve(PART + RATE);
        }
        Ok((segments, lang))
    }

    fn round2(x: f64) -> f64 {
        (x * 100.0).round() / 100.0
    }

    /// Recognises one part: returns the language and the segments (start, end in seconds, text)
    #[allow(clippy::type_complexity)]
    fn recognise(
        state: &mut whisper_rs::WhisperState,
        pcm: &[f32],
        lang: &str,
        threads: i32,
        cancel: &Arc<AtomicBool>,
        progress: impl Fn(i32) + 'static,
    ) -> anyhow::Result<(String, Vec<(f64, f64, String)>)> {
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_n_threads(threads);
        p.set_language(Some(if lang.is_empty() { "auto" } else { lang }));
        p.set_translate(false);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_special(false);
        p.set_print_timestamps(false);
        p.set_progress_callback_safe(move |v: i32| progress(v));
        // The abort callback is set with the raw functions: set_abort_callback_safe of whisper-rs 0.16 stores the closure as
        // Box<Box<dyn FnMut>> but reads it back as the closure itself, so it read random memory and aborted at random ("failed to
        // encode", error -6). Here whisper.cpp gets a plain C function and a pointer to the flag; the flag lives in `cancel` (an Arc
        // held by the caller) for longer than state.full, which is synchronous.
        unsafe extern "C" fn abort_cb(flag: *mut std::ffi::c_void) -> bool {
            // SAFETY: flag points to the AtomicBool inside `cancel`, alive while state.full runs (see above)
            unsafe { (*(flag as *const AtomicBool)).load(Ordering::SeqCst) }
        }
        // SAFETY: see abort_cb
        unsafe {
            p.set_abort_callback(Some(abort_cb));
            p.set_abort_callback_user_data(Arc::as_ptr(cancel) as *mut std::ffi::c_void);
        }
        state.full(p, pcm).map_err(|e| anyhow::anyhow!("whisper: {e}"))?;
        let lang_now = whisper_rs::get_lang_str(state.full_lang_id_from_state()).unwrap_or("").to_string();
        let mut out = Vec::new();
        for seg in state.as_iter() {
            let text = seg.to_str_lossy().map(|t| t.trim().to_string()).unwrap_or_default();
            // (Whisper writes [Music], (applause) etc. for sounds without speech: left out)
            if text.is_empty() || (text.starts_with('[') && text.ends_with(']')) || (text.starts_with('(') && text.ends_with(')')) {
                continue;
            }
            out.push((seg.start_timestamp() as f64 / 100.0, seg.end_timestamp() as f64 / 100.0, text));
        }
        Ok((lang_now, out))
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
mod engine {
    use serde_json::Value;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    pub fn transcribe(
        _: &std::path::Path,
        _: &std::path::Path,
        _: &str,
        _: i64,
        _: &Arc<AtomicBool>,
        _: Arc<dyn Fn(i64) + Send + Sync>,
    ) -> anyhow::Result<(Vec<Value>, String)> {
        anyhow::bail!("not supported")
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
mod tests {
    use super::engine::*;
    use std::sync::{atomic::AtomicBool, Arc};

    #[test]
    fn resampling_and_cutting() {
        // 1 second of 44.1 kHz stereo in two blocks -> about 16000 samples of mono
        let (mut pos, mut last, mut out) = (0f64, 0f32, Vec::new());
        let block = vec![vec![0.5f32; 22_050], vec![-0.5f32; 22_050]];
        resample(&block, 44_100, &mut pos, &mut last, &mut out);
        resample(&block, 44_100, &mut pos, &mut last, &mut out);
        assert!((15_990..=16_000).contains(&out.len()), "{}", out.len());
        assert!(out.iter().all(|x| x.abs() < 1e-6), "stereo mixed to mono");
        // A quiet half second near the end of a part is found
        let mut buf = vec![0.3f32; 30 * 16_000];
        for x in &mut buf[25 * 16_000..25 * 16_000 + 8_000] {
            *x = 0.0;
        }
        let cut = cut_point(&buf);
        assert!((25 * 16_000..25 * 16_000 + 8_000).contains(&cut), "{cut}");
    }

    /// A real transcription, several times in a row (only with E2E_WHISPER_MODEL = path of ggml-tiny.bin and E2E_WHISPER_AUDIO = a WAV
    /// file with English speech; otherwise it does nothing). Guards against aborts that are not asked for (see recognise).
    #[test]
    fn real_transcription() {
        let (Ok(model), Ok(audio)) = (std::env::var("E2E_WHISPER_MODEL"), std::env::var("E2E_WHISPER_AUDIO")) else { return };
        if !super::supported() {
            return;
        }
        for _ in 0..5 {
            let cancel = Arc::new(AtomicBool::new(false));
            let (segs, lang) = transcribe(audio.as_ref(), model.as_ref(), "", 6, &cancel, Arc::new(|_| {})).expect("transcribed");
            assert_eq!(lang, "en");
            assert!(!segs.is_empty());
        }
    }
}
