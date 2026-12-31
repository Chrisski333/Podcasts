//! CarPlay (since 3.5.4, iOS only): the Rust side of src-tauri/ios/CarPlay (a Swift package linked into the app by build.rs).
//!
//! - lists: the same three lists as for Android Auto (Up Next, Continue listening, the newest episodes; see mobile::library) go to
//!   Swift with podcasts_carplay_library
//! - player state: the state the UI reports (media:state, see mobile::state) goes to Swift with podcasts_carplay_state
//! - actions: Swift calls on_action with JSON ({ action: 'playId', id } / { action: 'state' }; since 3.5.5 also { action: 'shortcut',
//!   kind } of the quick actions and Siri, see shortcuts.rs); it is passed to the UI as 'media:remote'
//!
//! Whether CarPlay shows the app at all depends on the signing and the Info.plist (see the top of CarPlay.swift). On other platforms
//! every function here does nothing.

use crate::core::Core;
use serde_json::Value;
use std::sync::Arc;

#[cfg(target_os = "ios")]
mod ffi {
    use std::ffi::c_char;
    unsafe extern "C" {
        pub fn podcasts_carplay_register(cb: extern "C" fn(*const c_char));
        pub fn podcasts_carplay_library(json: *const c_char);
        pub fn podcasts_carplay_state(json: *const c_char);
    }
}

#[cfg(target_os = "ios")]
static CORE: std::sync::OnceLock<Arc<Core>> = std::sync::OnceLock::new();

/// An action of CarPlay (JSON text from Swift) -> the UI
#[cfg(target_os = "ios")]
extern "C" fn on_action(p: *const std::ffi::c_char) {
    if p.is_null() {
        return;
    }
    // SAFETY: Swift passes a NUL-terminated string that lives during the call
    let text = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned();
    if let (Ok(v), Some(core)) = (serde_json::from_str::<Value>(&text), CORE.get()) {
        // (a quick action of the app icon or a Siri suggestion, see shortcuts.rs)
        if v["action"] == "shortcut" {
            crate::shortcuts::arrived(&v);
        }
        core.emit("media:remote", v);
    }
}

/// Hands a JSON value to a function of the Swift part
#[cfg(target_os = "ios")]
fn send(f: unsafe extern "C" fn(*const std::ffi::c_char), v: &Value) {
    if let Ok(s) = std::ffi::CString::new(v.to_string()) {
        // SAFETY: the Swift function copies the string before it returns
        unsafe { f(s.as_ptr()) }
    }
}

/// Registers the callback for the actions (at the program start)
pub fn start(core: &Arc<Core>) {
    #[cfg(target_os = "ios")]
    {
        let _ = CORE.set(core.clone());
        // SAFETY: on_action stays valid for the whole run of the program
        unsafe { ffi::podcasts_carplay_register(on_action) }
    }
    #[cfg(not(target_os = "ios"))]
    let _ = core;
}

/// The lists { queue, continue, latest }
pub fn library(v: &Value) {
    #[cfg(target_os = "ios")]
    send(ffi::podcasts_carplay_library, v);
    #[cfg(not(target_os = "ios"))]
    let _ = v;
}

/// The player state of the UI
pub fn state(v: &Value) {
    #[cfg(target_os = "ios")]
    send(ffi::podcasts_carplay_state, v);
    #[cfg(not(target_os = "ios"))]
    let _ = v;
}
