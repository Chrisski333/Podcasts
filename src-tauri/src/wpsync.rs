//! Synchronisation through WordPress (plugin 'AUTEVICO Mediaverse Podcasts Sync', folder wordpress/mediaverse-podcasts-sync of this
//! repository). sync.rs does the merging; this file is the storage it uses instead of a folder (see [`WpStore`]) and the registration.
//!
//! Keys (the same derivation as the plugin's page in the browser, assets/admin.js):
//!   master = PBKDF2-SHA256(password, 'mediaverse-podcasts-sync:v1:' + user name in lower case, 600,000 rounds, 32 bytes)
//!   auth   = HMAC-SHA256(master, 'auth')  - proves the password to WordPress (which stores only a hash of it)
//!   enc    = HMAC-SHA256(master, 'enc')   - encrypts the data (AES-256-GCM); never leaves the device
//! So WordPress never learns the password nor the key of the data: it stores data it cannot read (end-to-end encryption).
//!
//! Each device has its own Ed25519 key pair and signs every request (see rest.php of the plugin); WordPress knows only the public key.
//! The registration: the device sends user name, auth, its public key and the SHA-256 of a registration code it shows; the user enters the
//! code in WordPress, which then activates the device.
//!
//! Stored data of a device: 'MPS1' + IV (12 bytes) + tag (16 bytes) + AES-256-GCM of the gzipped sync file (format of sync.rs); the
//! additional data of the encryption is the device id, so the server cannot pass off the data of one device as another's.

use crate::core::{Core, now_ms};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signer, SigningKey};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

/// Rounds of PBKDF2 (the plugin reports the number it expects in /config)
pub const ITERATIONS: u32 = 600_000;
/// Start of the stored data
const MAGIC: &[u8; 4] = b"MPS1";
/// Salt prefix of the key derivation
const SALT: &str = "mediaverse-podcasts-sync:v1:";
/// Characters of the registration code (without 0/O and 1/I, which are easily confused)
const CODE_CHARS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// Identification of the plugin in /config
const APP_ID: &str = "mediaverse-podcasts-sync";
/// Route of the REST interface of the plugin
const ROUTE: &str = "mediaverse-podcasts-sync/v1";

/// An error of the synchronisation through WordPress: a code (shown translated by the UI, e.g. 'password', 'https', 'not_found') and
/// optionally the HTTP status and a message of the server
#[derive(Debug, Clone)]
pub struct WpError {
    pub code: String,
    pub status: u16,
    pub message: String,
}

impl WpError {
    pub fn new(code: &str) -> Self {
        WpError { code: code.into(), status: 0, message: String::new() }
    }
}
impl std::fmt::Display for WpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.code)
    }
}
impl std::error::Error for WpError {}

/// Keys derived from the password: auth (hex) and enc (32 bytes)
pub struct Keys {
    pub auth: String,
    pub enc: [u8; 32],
}

/// Derives the keys from the password (600,000 rounds take a moment: runs on a blocking thread)
pub async fn derive_keys(password: &str, user: &str) -> anyhow::Result<Keys> {
    use unicode_normalization::UnicodeNormalization;
    let pw: String = password.nfc().collect();
    let salt = format!("{SALT}{}", user.trim().to_lowercase());
    tokio::task::spawn_blocking(move || {
        let mut master = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(pw.as_bytes(), salt.as_bytes(), ITERATIONS, &mut master);
        let mac = |label: &[u8]| -> [u8; 32] {
            let mut m = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(&master).expect("any key length");
            m.update(label);
            m.finalize().into_bytes().into()
        };
        Keys { auth: hex::encode(mac(b"auth")), enc: mac(b"enc") }
    })
    .await
    .map_err(Into::into)
}

/// New registration code of 8 characters ('K7Q4-M2XP') and its hash as the plugin computes it (SHA-256 of the code without the dash)
pub fn new_code() -> (String, String) {
    let bytes: [u8; 8] = rand::random();
    let c: String = bytes.iter().map(|b| CODE_CHARS[(*b % 32) as usize] as char).collect();
    (format!("{}-{}", &c[..4], &c[4..]), hex::encode(Sha256::digest(c.as_bytes())))
}

/// Encrypts the gzipped sync file of a device
pub fn encrypt(gz: &[u8], key: &[u8; 32], device_id: &str) -> Vec<u8> {
    let iv: [u8; 12] = rand::random();
    let cipher = Aes256Gcm::new_from_slice(key).expect("32 byte key");
    // (the result of aes-gcm is the encrypted data followed by the 16 bytes of the tag; stored is IV, tag, data)
    let out = cipher.encrypt(&Nonce::from(iv), Payload { msg: gz, aad: device_id.as_bytes() }).expect("encryption cannot fail");
    let (body, tag) = out.split_at(out.len() - 16);
    [MAGIC.as_slice(), &iv, tag, body].concat()
}

/// Decrypts the data of a device; fails if the data was changed or encrypted with another key ('bad_data')
pub fn decrypt(buf: &[u8], key: &[u8; 32], device_id: &str) -> Result<Vec<u8>, WpError> {
    if buf.len() < 32 || &buf[..4] != MAGIC {
        return Err(WpError::new("bad_data"));
    }
    let cipher = Aes256Gcm::new_from_slice(key).expect("32 byte key");
    let iv: [u8; 12] = buf[4..16].try_into().expect("12 bytes");
    let joined = [&buf[32..], &buf[16..32]].concat();
    cipher.decrypt(&Nonce::from(iv), Payload { msg: &joined, aad: device_id.as_bytes() }).map_err(|_| WpError::new("bad_data"))
}

/// http(s) only; plain http only for the own computer (tests) - everything else needs HTTPS
fn check_url(u: &str) -> Result<(), WpError> {
    let x = url::Url::parse(u).map_err(|_| WpError::new("bad_url"))?;
    match x.scheme() {
        "https" => Ok(()),
        "http" if matches!(x.host_str(), Some("localhost" | "127.0.0.1" | "[::1]" | "::1")) => Ok(()),
        "http" => Err(WpError::new("https")),
        _ => Err(WpError::new("bad_url")),
    }
}

/// JSON of an answer; an error status becomes a WpError with the code the plugin sends (or 'http_<status>')
async fn json_of(res: reqwest::Response) -> Result<Value, WpError> {
    let status = res.status();
    let j: Option<Value> = res.json().await.ok();
    if !status.is_success() {
        let j = j.unwrap_or(Value::Null);
        return Err(WpError {
            code: j["code"].as_str().map(String::from).unwrap_or_else(|| format!("http_{}", status.as_u16())),
            status: status.as_u16(),
            message: j["message"].as_str().unwrap_or("").to_string(),
        });
    }
    Ok(j.unwrap_or_else(|| json!({})))
}

/// A network error as WpError 'network'
fn net(e: reqwest::Error) -> WpError {
    WpError { code: "network".into(), status: 0, message: e.to_string() }
}

/// Finds the address of the synchronisation: the one shown on the plugin's page, or just the address of the website (then
/// /wp-json/<ROUTE>, and for websites without 'pretty' addresses ?rest_route=/<ROUTE>). Returns the base address and the configuration.
pub async fn discover(core: &Arc<Core>, input: &str) -> Result<(String, Value), WpError> {
    let mut u = input.trim().trim_end_matches('/').to_string();
    // (without a scheme: https - only the own computer is reached with http, see check_url)
    if !u.contains("://") {
        let local = regex::Regex::new(r"(?i)^(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(/|$)").unwrap().is_match(&u);
        u = format!("{}{u}", if local { "http://" } else { "https://" });
    }
    check_url(&u)?;
    let tries = if u.contains("/wp-json/") || u.contains("rest_route=") {
        vec![u.clone()]
    } else {
        vec![u.clone(), format!("{u}/wp-json/{ROUTE}"), format!("{u}/?rest_route=/{ROUTE}")]
    };
    let mut last = WpError::new("not_found");
    for base in tries {
        match core.http.get(format!("{base}/config")).header("Accept", "application/json").send().await {
            Ok(res) => {
                let ok = res.status().is_success();
                if let Ok(j) = res.json::<Value>().await
                    && ok
                    && j["app"] == APP_ID
                {
                    return Ok((base, j));
                }
            }
            Err(e) => last = net(e),
        }
    }
    Err(last)
}

/// Result of a registration: the code to enter in WordPress, its expiry, the base address, the user name and the secret of the device
/// (stored by the program in the key store of the system, see secrets.rs)
pub struct Registered {
    pub code: String,
    pub expires: i64,
    pub base: String,
    pub user: String,
    pub secret: Value,
}

/// Registers this device. p = { url, user, password }
pub async fn register(core: &Arc<Core>, url: &str, user: &str, password: &str) -> Result<Registered, WpError> {
    let (base, config) = discover(core, url).await?;
    if config["iterations"].as_u64().is_some_and(|n| n != ITERATIONS as u64) {
        return Err(WpError::new("version"));
    }
    let keys = derive_keys(password, user).await.map_err(|_| WpError::new("keys"))?;
    let seed: [u8; 32] = rand::random();
    let pubkey = hex::encode(SigningKey::from_bytes(&seed).verifying_key().to_bytes());
    let (code, hash) = new_code();
    let device_id = core.set().s("deviceId");
    let body = json!({
        "user": user, "auth": keys.auth, "device": device_id, "name": core.host_name(), "platform": Core::platform_name(),
        "app": format!("Podcasts {}", core.version), "pubkey": pubkey, "code": hash,
    });
    let res = core.http.post(format!("{base}/register")).header("Accept", "application/json").json(&body).send().await.map_err(net)?;
    let j = json_of(res).await?;
    Ok(Registered {
        code,
        expires: j["expires"].as_i64().unwrap_or(0) * 1000,
        base,
        user: j["user"].as_str().unwrap_or(user).to_string(),
        secret: json!({ "priv": B64.encode(seed), "pub": pubkey, "enc": B64.encode(keys.enc) }),
    })
}

/// Configuration of the WordPress store: address, user, device id and the secret { priv, enc } (base64)
#[derive(Clone)]
pub struct WpCfg {
    pub base: String,
    pub user: String,
    pub device_id: String,
    pub priv_key: [u8; 32],
    pub enc: [u8; 32],
}

impl WpCfg {
    /// Builds the configuration from the stored secret (None if it is incomplete)
    pub fn new(base: &str, user: &str, device_id: &str, secret: &Value) -> Option<WpCfg> {
        let b = |k: &str| -> Option<[u8; 32]> { B64.decode(secret[k].as_str()?).ok()?.try_into().ok() };
        Some(WpCfg { base: base.into(), user: user.into(), device_id: device_id.into(), priv_key: b("priv")?, enc: b("enc")? })
    }
}

/// Storage of the sync files on the WordPress website. state: 'unknown', 'active', 'pending' (waiting for the code), 'password' (the
/// password was changed in WordPress), 'removed' (the device was removed or its code expired), 'forbidden' (the user may no longer
/// synchronise); interval = minutes between two rounds (setting of the plugin).
pub struct WpStore {
    cfg: WpCfg,
    key: SigningKey,
    core: Arc<Core>,
    last_ts: AtomicI64,
    pub state: String,
    pub interval: i64,
    pub expires: i64,
    /// Whether the own data was sent since the start (sync.rs skips writing unchanged data only then)
    pub written: bool,
}

impl WpStore {
    pub fn new(core: Arc<Core>, cfg: WpCfg) -> WpStore {
        let key = SigningKey::from_bytes(&cfg.priv_key);
        WpStore { cfg, key, core, last_ts: AtomicI64::new(0), state: "unknown".into(), interval: 5, expires: 0, written: false }
    }

    /// Signed request; the time stamps are strictly increasing (the plugin refuses a time it has seen). Errors that change the state of the
    /// device are noted.
    async fn req(&mut self, method: &str, route: &str, body: Option<Value>) -> Result<Value, WpError> {
        let data = body.map(|b| b.to_string()).unwrap_or_default();
        let ts = now_ms().max(self.last_ts.load(Ordering::SeqCst) + 1);
        self.last_ts.store(ts, Ordering::SeqCst);
        let msg = [method, route, &self.cfg.user, &self.cfg.device_id, &ts.to_string(), &hex::encode(Sha256::digest(data.as_bytes()))].join("\n");
        let sig = B64.encode(self.key.sign(msg.as_bytes()).to_bytes());
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
        let mut r = self
            .core
            .http
            .request(m, format!("{}{route}", self.cfg.base))
            .header("Accept", "application/json")
            .header("X-Podcasts-User", &self.cfg.user)
            .header("X-Podcasts-Device", &self.cfg.device_id)
            .header("X-Podcasts-Time", ts.to_string())
            .header("X-Podcasts-Signature", sig)
            .timeout(std::time::Duration::from_secs(60));
        if !data.is_empty() {
            r = r.header("Content-Type", "application/json").body(data);
        }
        let res = r.send().await.map_err(net)?;
        match json_of(res).await {
            Ok(j) => {
                if let Some(i) = j["interval"].as_i64().filter(|i| *i > 0) {
                    self.interval = i;
                }
                Ok(j)
            }
            Err(e) => {
                let st = match e.code.as_str() {
                    "unknown_device" => Some("removed"),
                    "password" => Some("password"),
                    "pending" => Some("pending"),
                    "forbidden" => Some("forbidden"),
                    _ => None,
                };
                if let Some(st) = st {
                    self.state = st.into();
                }
                Err(e)
            }
        }
    }

    /// Asks for the state (also while waiting for the registration code)
    pub async fn check(&mut self) -> Result<(), WpError> {
        let j = self.req("GET", "/status", None).await?;
        self.state = j["state"].as_str().unwrap_or("unknown").to_string();
        self.expires = j["expires"].as_i64().unwrap_or(0) * 1000;
        Ok(())
    }

    /// The other devices: (device id, key that changes with the content, { name, platform, written, version })
    pub async fn list(&mut self) -> Result<Vec<(String, String)>, WpError> {
        let j = self.req("GET", "/files", None).await?;
        Ok(j["files"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|f| Some((f["device"].as_str()?.to_string(), f["etag"].as_str().map(String::from).unwrap_or_else(|| f["etag"].to_string()))))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// The decrypted data of a device
    pub async fn read(&mut self, name: &str) -> Result<Vec<u8>, WpError> {
        let j = self.req("GET", &format!("/file/{name}"), None).await?;
        let buf = B64.decode(j["data"].as_str().unwrap_or("")).map_err(|_| WpError::new("bad_data"))?;
        decrypt(&buf, &self.cfg.enc, name)
    }

    /// Sends the own data (encrypted)
    pub async fn write(&mut self, gz: &[u8]) -> Result<(), WpError> {
        let data = B64.encode(encrypt(gz, &self.cfg.enc, &self.cfg.device_id));
        self.req("PUT", "/file", Some(json!({ "data": data }))).await?;
        self.written = true;
        Ok(())
    }

    /// New password (after it was changed in WordPress): proves it and uses the new key from now on. Returns the new key (base64).
    pub async fn repass(&mut self, password: &str) -> Result<String, WpError> {
        let keys = derive_keys(password, &self.cfg.user).await.map_err(|_| WpError::new("keys"))?;
        self.req("POST", "/repass", Some(json!({ "auth": keys.auth }))).await?;
        self.cfg.enc = keys.enc;
        self.state = "active".into();
        self.written = false;
        Ok(B64.encode(keys.enc))
    }

    /// Leaves the synchronisation (switched off in the program); errors do not matter - the device is forgotten here anyway
    pub async fn leave(&mut self) {
        let _ = self.req("DELETE", "/device", None).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn keys_and_crypto() {
        let k = derive_keys("secret", " Anna ").await.unwrap();
        assert_eq!(k.auth.len(), 64);
        let k2 = derive_keys("secret", "anna").await.unwrap();
        assert_eq!(k.auth, k2.auth); // (user name trimmed and in lower case)
        let data = b"hello world";
        let enc = encrypt(data, &k.enc, "dev1");
        assert_eq!(&enc[..4], b"MPS1");
        assert_eq!(decrypt(&enc, &k.enc, "dev1").unwrap(), data);
        assert!(decrypt(&enc, &k.enc, "dev2").is_err()); // other device id
        let mut bad = enc.clone();
        bad[40] ^= 1;
        assert!(decrypt(&bad, &k.enc, "dev1").is_err());
    }

    #[test]
    fn code() {
        let (c, h) = new_code();
        assert_eq!(c.len(), 9);
        assert_eq!(&c[4..5], "-");
        assert_eq!(h, hex::encode(Sha256::digest(c.replace('-', "").as_bytes())));
        assert!(check_url("https://x.org").is_ok());
        assert!(check_url("http://localhost:8080").is_ok());
        assert_eq!(check_url("http://x.org").unwrap_err().code, "https");
    }
}
