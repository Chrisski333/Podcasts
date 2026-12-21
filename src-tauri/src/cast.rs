//! Playback on a Chromecast (or another Google Cast device: Google/Nest speakers, TVs with Chromecast built in).
//!
//! Finding devices: they announce themselves in the local network by mDNS as '_googlecast._tcp' (TXT 'fn' = the name the user gave the
//! device, 'md' = the model). A search runs for DISCOVER_SECS after the user opens the device menu; found devices are reported to the UI
//! as they come ('cast:devices').
//!
//! Playing: the Cast protocol (CASTV2) - a TLS connection to port 8009 of the device; messages are framed as a 4-byte length (big
//! endian) followed by a protocol buffer 'CastMessage' (source, destination, namespace, JSON text). The program starts Google's 'Default
//! Media Receiver' on the device and hands it the address of the episode from the feed - the device loads the file itself (a downloaded
//! file on this computer is not reachable for it). Play, pause, seek and speed are sent to it; its state (position, duration, playing /
//! paused / finished) is asked for every second and reported to the UI ('cast:status'), which shows it in the player like a local
//! playback (see 'Chromecast and AirPlay' in app.js). A lost connection ends the session ('cast:status' with state 'ENDED').
//!
//! Chromecast devices identify themselves with certificates of their own that no public authority signed; as with every Cast sender, the
//! certificate is not checked (the connection is still encrypted, and it only goes to an address in the local network that the device
//! announced itself).

use crate::core::{Core, lock};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

/// How long a search for devices runs
const DISCOVER_SECS: u64 = 8;
/// Google's Default Media Receiver (plays audio and video addresses)
const APP_ID: &str = "CC1AD845";
const NS_CONN: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
const SENDER: &str = "sender-0";
const RECEIVER: &str = "receiver-0";

/// A Cast device in the network
#[derive(Clone, Debug)]
struct Device {
    id: String,
    name: String,
    model: String,
    addr: SocketAddr,
}

/// Commands for a running session
#[derive(Debug)]
enum Cmd {
    Load(Value),
    Play,
    Pause,
    Seek(f64),
    Rate(f64),
    Stop,
}

/// The running session: its command channel, the device and a number that tells sessions apart
struct Session {
    tx: mpsc::UnboundedSender<Cmd>,
    device: Device,
    no: u64,
}

/// State of the Cast support (part of Core)
#[derive(Default)]
pub struct Cast {
    devices: Mutex<Vec<Device>>,
    discovering: AtomicBool,
    session: Mutex<Option<Session>>,
    sessions: AtomicU64,
}

/* ---------- Messages (protocol buffer CastMessage, written and read by hand - it has only six simple fields) ---------- */

fn varint(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

/// A framed CastMessage with a text payload: protocol_version = 0 (1), source_id (2), destination_id (3), namespace (4),
/// payload_type = STRING (5), payload_utf8 (6)
pub fn encode(source: &str, dest: &str, ns: &str, payload: &str) -> Vec<u8> {
    let mut m = vec![0x08, 0x00];
    for (tag, s) in [(0x12u8, source), (0x1a, dest), (0x22, ns)] {
        m.push(tag);
        varint(s.len() as u64, &mut m);
        m.extend_from_slice(s.as_bytes());
    }
    m.extend_from_slice(&[0x28, 0x00, 0x32]);
    varint(payload.len() as u64, &mut m);
    m.extend_from_slice(payload.as_bytes());
    let mut out = (m.len() as u32).to_be_bytes().to_vec();
    out.extend(m);
    out
}

/// A received message: (source, namespace, JSON payload); None if it has no text payload
pub fn decode(buf: &[u8]) -> Option<(String, String, Value)> {
    let (mut i, mut source, mut ns, mut payload) = (0usize, String::new(), String::new(), None);
    let read_varint = |i: &mut usize| -> Option<u64> {
        let (mut v, mut shift) = (0u64, 0);
        loop {
            let b = *buf.get(*i)?;
            *i += 1;
            v |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Some(v);
            }
            shift += 7;
            if shift > 63 {
                return None;
            }
        }
    };
    while i < buf.len() {
        let key = read_varint(&mut i)?;
        let (field, wire) = (key >> 3, key & 7);
        match wire {
            0 => {
                read_varint(&mut i)?;
            }
            2 => {
                let len = read_varint(&mut i)? as usize;
                let data = buf.get(i..i.checked_add(len)?)?;
                i += len;
                let s = || String::from_utf8_lossy(data).into_owned();
                match field {
                    2 => source = s(),
                    4 => ns = s(),
                    6 => payload = serde_json::from_slice::<Value>(data).ok(),
                    _ => {}
                }
            }
            _ => return None,
        }
    }
    Some((source, ns, payload?))
}

/* ---------- Finding devices ---------- */

/// The known devices for the UI: [{ id, name, model }]
fn device_list(core: &Arc<Core>) -> Value {
    json!(lock(&core.cast.devices).iter().map(|d| json!({ "id": d.id, "name": d.name, "model": d.model })).collect::<Vec<_>>())
}

/// Starts a search for devices (if none runs) and returns the devices known so far; the search reports what it finds through
/// 'cast:devices' { devices, searching }
pub fn discover(core: &Arc<Core>) -> Value {
    if !core.cast.discovering.swap(true, Ordering::SeqCst) {
        let c = core.clone();
        tauri::async_runtime::spawn(async move {
            crate::mobile::multicast(&c, true);
            let c2 = c.clone();
            let _ = tokio::task::spawn_blocking(move || browse(&c2)).await;
            crate::mobile::multicast(&c, false);
            c.cast.discovering.store(false, Ordering::SeqCst);
            c.emit("cast:devices", json!({ "devices": device_list(&c), "searching": false }));
        });
    }
    json!({ "devices": device_list(core), "searching": true, "active": active(core) })
}

/// The mDNS search itself (blocking, DISCOVER_SECS long)
fn browse(core: &Arc<Core>) {
    use mdns_sd::{ServiceDaemon, ServiceEvent};
    let Ok(daemon) = ServiceDaemon::new() else { return };
    let Ok(rx) = daemon.browse("_googlecast._tcp.local.") else { return };
    let end = std::time::Instant::now() + Duration::from_secs(DISCOVER_SECS);
    while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
        let Ok(ev) = rx.recv_timeout(left) else { break };
        if let ServiceEvent::ServiceResolved(info) = ev {
            let Some(ip) = info.get_addresses_v4().into_iter().next() else { continue };
            let id = info.get_property_val_str("id").map(String::from).unwrap_or_else(|| info.fullname.clone());
            let name = info.get_property_val_str("fn").map(String::from).unwrap_or_else(|| info.fullname.split('.').next().unwrap_or("Chromecast").to_string());
            let model = info.get_property_val_str("md").unwrap_or("").to_string();
            // (Cast groups of several speakers announce themselves too and work the same way)
            let d = Device { id, name, model, addr: SocketAddr::new(ip.into(), info.port) };
            {
                let mut list = lock(&core.cast.devices);
                list.retain(|x| x.id != d.id);
                list.push(d);
                list.sort_by_key(|x| x.name.to_lowercase());
            }
            core.emit("cast:devices", json!({ "devices": device_list(core), "searching": true }));
        }
    }
    let _ = daemon.stop_browse("_googlecast._tcp.local.");
    let _ = daemon.shutdown();
}

/// The device of the running session: { id, name } or null
pub fn active(core: &Arc<Core>) -> Value {
    lock(&core.cast.session).as_ref().map(|s| json!({ "id": s.device.id, "name": s.device.name })).unwrap_or(Value::Null)
}

/* ---------- Connection ---------- */

/// Accepts the device's own certificate (see the top of this file) but still checks the signatures of the handshake
#[derive(Debug)]
struct AnyCert(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyCert {
    fn verify_server_cert(
        &self,
        _end: &rustls::pki_types::CertificateDer<'_>,
        _inter: &[rustls::pki_types::CertificateDer<'_>],
        _name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

type Tls = tokio_rustls::client::TlsStream<tokio::net::TcpStream>;

/// Opens the encrypted connection to a device
async fn open(addr: SocketAddr) -> Result<Tls> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCert(provider)))
        .with_no_client_auth();
    let tcp = tokio::time::timeout(Duration::from_secs(6), tokio::net::TcpStream::connect(addr)).await??;
    tcp.set_nodelay(true)?;
    let name = rustls::pki_types::ServerName::IpAddress(addr.ip().into());
    Ok(tokio::time::timeout(Duration::from_secs(6), tokio_rustls::TlsConnector::from(Arc::new(cfg)).connect(name, tcp)).await??)
}

/// Reads one message (None = a message without text payload, which is skipped)
async fn read_msg<R: AsyncReadExt + Unpin>(r: &mut R) -> Result<Option<(String, String, Value)>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let n = u32::from_be_bytes(len) as usize;
    if n > 1 << 20 {
        bail!("message too large");
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf).await?;
    Ok(decode(&buf))
}

/// Writer side of a session with the request numbering
struct Out<W> {
    w: W,
    req: i64,
}

impl<W: AsyncWriteExt + Unpin> Out<W> {
    async fn send(&mut self, dest: &str, ns: &str, mut v: Value) -> Result<i64> {
        self.req += 1;
        if v.get("requestId").is_none() && ns != NS_CONN && ns != NS_HEARTBEAT {
            v["requestId"] = json!(self.req);
        }
        self.w.write_all(&encode(SENDER, dest, ns, &v.to_string())).await?;
        self.w.flush().await?;
        Ok(self.req)
    }
}

/// Connects to a device and starts the media receiver on it (a running session to another device is ended first). The media is
/// loaded with 'cast:cmd' load.
pub async fn connect(core: &Arc<Core>, id: &str) -> Result<Value> {
    let device = lock(&core.cast.devices).iter().find(|d| d.id == id).cloned().ok_or_else(|| anyhow!("device not found"))?;
    stop(core);
    let tls = open(device.addr).await?;
    let (mut rd, wr) = tokio::io::split(tls);
    let mut out = Out { w: wr, req: 0 };
    out.send(RECEIVER, NS_CONN, json!({ "type": "CONNECT" })).await?;
    out.send(RECEIVER, NS_RECEIVER, json!({ "type": "LAUNCH", "appId": APP_ID })).await?;
    // Wait for the receiver to run: its status names the 'transportId' to which the media commands go
    let (transport, session_id) = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let Some((_, ns, v)) = read_msg(&mut rd).await? else { continue };
            if ns == NS_HEARTBEAT && v["type"] == "PING" {
                out.send(RECEIVER, NS_HEARTBEAT, json!({ "type": "PONG" })).await?;
            }
            if ns == NS_RECEIVER {
                if v["type"] == "LAUNCH_ERROR" {
                    bail!("launch failed: {}", v["reason"].as_str().unwrap_or(""));
                }
                if let Some(app) = v["status"]["applications"].as_array().and_then(|a| a.iter().find(|x| x["appId"] == APP_ID))
                    && let Some(t) = app["transportId"].as_str()
                {
                    return Ok::<_, anyhow::Error>((t.to_string(), app["sessionId"].as_str().unwrap_or("").to_string()));
                }
            }
        }
    })
    .await??;
    out.send(&transport, NS_CONN, json!({ "type": "CONNECT" })).await?;
    let (tx, rx) = mpsc::unbounded_channel();
    let no = core.cast.sessions.fetch_add(1, Ordering::SeqCst) + 1;
    *lock(&core.cast.session) = Some(Session { tx, device: device.clone(), no });
    let c = core.clone();
    let name = device.name.clone();
    tauri::async_runtime::spawn(async move {
        let r = run(&c, rd, out, rx, transport, session_id, name).await;
        // (only if this session is still the current one - a new one may have replaced it)
        let mut s = lock(&c.cast.session);
        if s.as_ref().is_some_and(|x| x.no == no) {
            *s = None;
            drop(s);
            c.emit("cast:status", json!({ "state": "ENDED", "error": r.err().map(|e| e.to_string()) }));
        }
    });
    Ok(json!({ "id": device.id, "name": device.name }))
}

/// The loop of a session: messages of the device, commands of the UI, every second the state of the media, every 5 seconds a heartbeat
async fn run<R: AsyncReadExt + Unpin + Send + 'static, W: AsyncWriteExt + Unpin>(
    core: &Arc<Core>,
    mut rd: R,
    mut out: Out<W>,
    mut rx: mpsc::UnboundedReceiver<Cmd>,
    transport: String,
    session_id: String,
    name: String,
) -> Result<()> {
    // Reading runs in its own task so that a message is never cut in half by the select below
    let (mtx, mut mrx) = mpsc::unbounded_channel();
    let reader = tokio::spawn(async move {
        loop {
            match read_msg(&mut rd).await {
                Ok(Some(m)) => {
                    if mtx.send(m).is_err() {
                        break;
                    }
                }
                Ok(None) => {}
                Err(_) => break,
            }
        }
    });
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut beat = 0u32;
    let mut media_session: Option<i64> = None;
    let mut duration: Option<f64> = None;
    let mut last_pong = std::time::Instant::now();
    let result = loop {
        tokio::select! {
            m = mrx.recv() => {
                let Some((_, ns, v)) = m else { break Err(anyhow!("connection closed")) };
                match (ns.as_str(), v["type"].as_str().unwrap_or("")) {
                    (NS_HEARTBEAT, "PING") => { out.send(RECEIVER, NS_HEARTBEAT, json!({ "type": "PONG" })).await?; }
                    (NS_HEARTBEAT, "PONG") => last_pong = std::time::Instant::now(),
                    (NS_CONN, "CLOSE") => break Ok(()),
                    // the receiver was stopped on the device (or another sender took it over)
                    (NS_RECEIVER, "RECEIVER_STATUS") => {
                        let apps = v["status"]["applications"].as_array().cloned().unwrap_or_default();
                        if !apps.iter().any(|a| a["sessionId"] == session_id.as_str()) {
                            break Ok(());
                        }
                    }
                    (NS_MEDIA, "MEDIA_STATUS") => {
                        if let Some(st) = v["status"].as_array().and_then(|a| a.first()) {
                            media_session = st["mediaSessionId"].as_i64().or(media_session);
                            if let Some(d) = st["media"]["duration"].as_f64() { duration = Some(d); }
                            core.emit("cast:status", json!({
                                "state": st["playerState"], "idle": st["idleReason"], "time": st["currentTime"], "duration": duration,
                                "rate": st["playbackRate"], "device": name,
                            }));
                        }
                    }
                    (NS_MEDIA, "LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST") => {
                        core.emit("cast:status", json!({ "state": "ERROR", "error": v["type"], "device": name }));
                    }
                    _ => {}
                }
            }
            c = rx.recv() => {
                let Some(c) = c else { break Ok(()) };
                let ms = media_session;
                match c {
                    Cmd::Load(m) => {
                        media_session = None;
                        duration = m["duration"].as_f64().filter(|d| *d > 0.0);
                        let art = m["art"].as_str().filter(|a| a.starts_with("http"));
                        let msg = json!({
                            "type": "LOAD", "sessionId": session_id, "autoplay": m["autoplay"].as_bool().unwrap_or(true),
                            "currentTime": m["start"].as_f64().unwrap_or(0.0), "playbackRate": m["rate"].as_f64().unwrap_or(1.0),
                            "media": {
                                "contentId": m["url"], "contentUrl": m["url"],
                                "contentType": m["mime"].as_str().filter(|x| !x.is_empty()).unwrap_or("audio/mpeg"),
                                "streamType": "BUFFERED",
                                "metadata": { "metadataType": 0, "title": m["title"], "subtitle": m["show"], "images": art.map(|a| vec![json!({ "url": a })]).unwrap_or_default() },
                            },
                        });
                        out.send(&transport, NS_MEDIA, msg).await?;
                    }
                    Cmd::Play | Cmd::Pause | Cmd::Seek(_) | Cmd::Rate(_) if ms.is_none() => {}
                    Cmd::Play => { out.send(&transport, NS_MEDIA, json!({ "type": "PLAY", "mediaSessionId": ms })).await?; }
                    Cmd::Pause => { out.send(&transport, NS_MEDIA, json!({ "type": "PAUSE", "mediaSessionId": ms })).await?; }
                    Cmd::Seek(t) => { out.send(&transport, NS_MEDIA, json!({ "type": "SEEK", "mediaSessionId": ms, "currentTime": t })).await?; }
                    Cmd::Rate(r) => { out.send(&transport, NS_MEDIA, json!({ "type": "SET_PLAYBACK_RATE", "mediaSessionId": ms, "playbackRate": r })).await?; }
                    Cmd::Stop => {
                        let _ = out.send(RECEIVER, NS_RECEIVER, json!({ "type": "STOP", "sessionId": session_id })).await;
                        let _ = out.send(&transport, NS_CONN, json!({ "type": "CLOSE" })).await;
                        break Ok(());
                    }
                }
            }
            _ = tick.tick() => {
                if media_session.is_some() {
                    out.send(&transport, NS_MEDIA, json!({ "type": "GET_STATUS", "mediaSessionId": media_session })).await?;
                }
                beat += 1;
                if beat.is_multiple_of(5) {
                    out.send(RECEIVER, NS_HEARTBEAT, json!({ "type": "PING" })).await?;
                }
                if last_pong.elapsed() > Duration::from_secs(20) {
                    break Err(anyhow!("device does not answer"));
                }
            }
        }
    };
    reader.abort();
    result
}

/// Ends the running session (the receiver on the device is stopped)
pub fn stop(core: &Arc<Core>) {
    if let Some(s) = lock(&core.cast.session).take() {
        let _ = s.tx.send(Cmd::Stop);
    }
}

/// A command for the running session: 'load' (arg = { url, mime, title, show, art, start, rate, autoplay, duration }), 'play', 'pause',
/// 'seek' (seconds), 'rate' (speed) or 'stop'
pub fn command(core: &Arc<Core>, cmd: &str, arg: &Value) -> Result<()> {
    if cmd == "stop" {
        stop(core);
        return Ok(());
    }
    let c = match cmd {
        "load" => Cmd::Load(arg.clone()),
        "play" => Cmd::Play,
        "pause" => Cmd::Pause,
        "seek" => Cmd::Seek(arg.as_f64().unwrap_or(0.0).max(0.0)),
        "rate" => Cmd::Rate(arg.as_f64().unwrap_or(1.0).clamp(0.25, 3.0)),
        _ => bail!("unknown command"),
    };
    let s = lock(&core.cast.session);
    let s = s.as_ref().ok_or_else(|| anyhow!("not connected"))?;
    s.tx.send(c).map_err(|_| anyhow!("not connected"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages() {
        let payload = json!({ "type": "PING" }).to_string();
        let f = encode(SENDER, RECEIVER, NS_HEARTBEAT, &payload);
        assert_eq!(u32::from_be_bytes(f[..4].try_into().unwrap()) as usize, f.len() - 4);
        let (src, ns, v) = decode(&f[4..]).unwrap();
        assert_eq!((src.as_str(), ns.as_str(), v["type"].as_str()), (SENDER, NS_HEARTBEAT, Some("PING")));
        // long payloads (length as a multi-byte varint)
        let big = json!({ "type": "X", "pad": "a".repeat(1000) }).to_string();
        let f = encode(SENDER, RECEIVER, NS_MEDIA, &big);
        assert_eq!(decode(&f[4..]).unwrap().2["pad"].as_str().unwrap().len(), 1000);
        // a message with a binary payload (field 7) has no text payload
        let mut m = vec![0x08, 0x00, 0x28, 0x01, 0x3a, 0x02, 0xff, 0xfe];
        assert!(decode(&m).is_none());
        m.truncate(1);
        assert!(decode(&m).is_none());
    }
}
