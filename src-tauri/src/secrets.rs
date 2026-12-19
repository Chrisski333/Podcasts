//! Secrets of the synchronisation (the gpodder password and the keys of the WordPress synchronisation) in the key store of the system:
//! the Keychain on macOS, the Credential Manager on Windows, the Secret Service (GNOME Keyring, KWallet) on Linux.
//!
//! The settings file only holds a marker 'key:<name>' that names the entry in the key store. Where the system offers no key store (e.g.
//! Linux without a running Secret Service, or Android/iOS for now) the secret is kept in the settings file, only base64 encoded - prefix
//! 'b64:' - which is no protection but keeps the synchronisation working. Values read from the key store are cached in memory (on macOS
//! every access may take a while and may even ask the user).

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// Service name of the entries in the key store
const SERVICE: &str = "com.autevico.mediaverse.podcasts";

/// Cache: stored marker -> secret
static CACHE: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

#[cfg(desktop)]
fn store_put(name: &str, secret: &str) -> bool {
    keyring::Entry::new(SERVICE, name).and_then(|e| e.set_password(secret)).is_ok()
}
#[cfg(desktop)]
fn store_get(name: &str) -> Option<String> {
    keyring::Entry::new(SERVICE, name).and_then(|e| e.get_password()).ok()
}
#[cfg(desktop)]
fn store_delete(name: &str) {
    let _ = keyring::Entry::new(SERVICE, name).and_then(|e| e.delete_credential());
}
#[cfg(not(desktop))]
fn store_put(_: &str, _: &str) -> bool {
    false
}
#[cfg(not(desktop))]
fn store_get(_: &str) -> Option<String> {
    None
}
#[cfg(not(desktop))]
fn store_delete(_: &str) {}

/// Stores a secret under `name` and returns the value for the settings file ('key:<name>' or, without a key store, 'b64:<data>')
pub fn seal(name: &str, secret: &str) -> String {
    let marker = if store_put(name, secret) && store_get(name).as_deref() == Some(secret) {
        format!("key:{name}")
    } else {
        format!("b64:{}", B64.encode(secret.as_bytes()))
    };
    crate::core::lock(&CACHE).insert(marker.clone(), secret.to_string());
    marker
}

/// The secret of a value of the settings file ('' if it cannot be read, e.g. the key store is not available any more)
pub fn open(v: &str) -> String {
    if v.is_empty() {
        return String::new();
    }
    if let Some(s) = crate::core::lock(&CACHE).get(v) {
        return s.clone();
    }
    let s = if let Some(name) = v.strip_prefix("key:") {
        store_get(name).unwrap_or_default()
    } else if let Some(b) = v.strip_prefix("b64:") {
        B64.decode(b).ok().and_then(|x| String::from_utf8(x).ok()).unwrap_or_default()
    } else {
        String::new()
    };
    if !s.is_empty() {
        crate::core::lock(&CACHE).insert(v.to_string(), s.clone());
    }
    s
}

/// Removes the secret of a value of the settings file from the key store
pub fn remove(v: &str) {
    crate::core::lock(&CACHE).remove(v);
    if let Some(name) = v.strip_prefix("key:") {
        store_delete(name);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn b64_fallback() {
        // (a value written without a key store can always be read)
        let v = format!("b64:{}", base64::Engine::encode(&super::B64, "pässword"));
        assert_eq!(super::open(&v), "pässword");
        assert_eq!(super::open("key:does-not-exist-test"), "");
        assert_eq!(super::open(""), "");
    }
}
