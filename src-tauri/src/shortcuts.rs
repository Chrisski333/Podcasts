//! Quick actions of the app icon and Siri suggestions (since 3.5.5; Android and iOS - on the desktop every function does nothing).
//!
//! - The UI sends the labels of the three quick actions in its language (app:shortcuts): 'Continue listening' (plays the last episode
//!   on), 'Latest episodes' and 'Up Next'. Android: dynamic shortcuts (src-tauri/android/.../AppExtras.kt); iOS: shortcut items of the
//!   app (src-tauri/ios/CarPlay/Sources/PodcastsCarPlay/Shortcuts.swift).
//! - iOS: each time the user uses one of these places, the UI donates it (app:donate) as an activity that Siri may suggest and that
//!   the Shortcuts app offers for a phrase of the user's own.
//! - A chosen quick action arrives as { action: 'shortcut', kind } (Android through the channel of mobile.rs, iOS through the callback of
//!   carplay.rs). It is kept here until the UI picks it up (app:shortcutTake) - after a cold start the UI is not loaded yet when it
//!   arrives - and also passed to the UI at once as 'media:remote' for a program that is already running.

use crate::core::Core;
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// The last quick action that the UI has not picked up yet: (kind, time in ms)
static PENDING: Mutex<Option<(String, i64)>> = Mutex::new(None);

/// A quick action arrived (called by mobile.rs and carplay.rs for the action 'shortcut')
pub fn arrived(v: &Value) {
    if let Some(k) = v["kind"].as_str().filter(|k| ["continue", "latest", "queue"].contains(k)) {
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some((k.to_string(), crate::core::now_ms()));
    }
}

/// The quick action waiting for the UI ('' if none, or if it is older than a minute) - taken, so that it runs once
pub fn take() -> String {
    match PENDING.lock().unwrap_or_else(|e| e.into_inner()).take() {
        Some((k, at)) if crate::core::now_ms() - at < 60_000 => k,
        _ => String::new(),
    }
}

#[cfg(target_os = "ios")]
mod ffi {
    use std::ffi::c_char;
    unsafe extern "C" {
        pub fn podcasts_shortcuts_install();
        pub fn podcasts_shortcuts_set(json: *const c_char);
        pub fn podcasts_shortcuts_donate(kind: *const c_char);
    }
}

/// At the start (iOS): adds the handlers of quick actions and Siri activities to the app delegate
pub fn install() {
    // SAFETY: a plain call without arguments; the Swift side works on the main thread
    #[cfg(target_os = "ios")]
    unsafe {
        ffi::podcasts_shortcuts_install()
    }
}

/// The labels of the quick actions: { items: [{ kind, label }] }
pub fn set(core: &Arc<Core>, v: Value) {
    #[cfg(target_os = "android")]
    crate::mobile::run_plugin(core, "shortcuts", v);
    #[cfg(target_os = "ios")]
    {
        let _ = core;
        if let Ok(s) = std::ffi::CString::new(v.to_string()) {
            // SAFETY: the Swift function copies the string before it returns
            unsafe { ffi::podcasts_shortcuts_set(s.as_ptr()) }
        }
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let _ = (core, v);
}

/// Donates a place (continue, latest, queue) as a Siri suggestion (iOS only)
pub fn donate(kind: &str) {
    #[cfg(target_os = "ios")]
    if let Ok(s) = std::ffi::CString::new(kind) {
        // SAFETY: as in set
        unsafe { ffi::podcasts_shortcuts_donate(s.as_ptr()) }
    }
    #[cfg(not(target_os = "ios"))]
    let _ = kind;
}

#[cfg(test)]
mod tests {
    #[test]
    fn pending_is_taken_once() {
        super::arrived(&serde_json::json!({ "action": "shortcut", "kind": "latest" }));
        assert_eq!(super::take(), "latest");
        assert_eq!(super::take(), "");
        super::arrived(&serde_json::json!({ "action": "shortcut", "kind": "nonsense" }));
        assert_eq!(super::take(), "");
    }
}
