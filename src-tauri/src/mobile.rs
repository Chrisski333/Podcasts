//! Bridge to the native Android part of the program (Kotlin, see src-tauri/android/ - copied into the generated Android project by
//! .github/workflows/android.yml).
//!
//! The WebView plays the episodes; Android itself knows nothing about that. The native part adds what a podcast player on Android needs:
//! - a foreground service ('mediaPlayback') while an episode plays, so that Android does not stop the program when the screen is switched
//!   off or another app is in front,
//! - a media session with a notification, controls on the lock screen, Bluetooth/headset buttons and Android Auto (browse list of Up
//!   next, Continue listening and the newest episodes),
//! - a home screen widget with the current episode and play/pause/skip buttons,
//! - the multicast lock that the Chromecast search (mDNS, see cast.rs) needs on Android (Wi-Fi drops multicast packets without it).
//!
//! Direction UI → Android: the UI reports the player state (media:state → state()); this module adds the library lists for Android Auto
//! (library(), sent when the queue or episodes change) and hands both to the Kotlin plugin 'MediaPlugin'.
//! Direction Android → UI: buttons of the notification, the lock screen, the widget, headsets and Android Auto arrive through a channel
//! (registered by start()) and are passed to the UI as the event 'media:remote' { action, id?, pos? } (see ui/app.js).
//!
//! iOS (since 3.5.4): the lists and the player state also go to CarPlay (see carplay.rs and src-tauri/ios/CarPlay).
//!
//! On the desktop every function here does nothing.

use crate::core::Core;
#[cfg(any(target_os = "android", target_os = "ios"))]
use serde_json::json;
use serde_json::Value;
use std::sync::Arc;

/// Handle of the Kotlin plugin, kept in the app state (Android only)
#[cfg(target_os = "android")]
pub struct Native(pub tauri::plugin::PluginHandle<tauri::Wry>);

/// The Tauri plugin that registers the Kotlin class com.autevico.mediaverse.podcasts.MediaPlugin (the package is the identifier of the
/// program in tauri.conf.json, which 'tauri android init' also uses as the package of the generated project)
pub fn init() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("podcastsmedia")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                use tauri::Manager;
                let h = _api.register_android_plugin("com.autevico.mediaverse.podcasts", "MediaPlugin")?;
                _app.manage(Native(h));
            }
            Ok(())
        })
        .build()
}

/// Queue of the commands for the Kotlin plugin: they are sent one after the other by one task (in their order, so that 'paused' never
/// overtakes 'playing'), without blocking the caller - a call into Android waits for the main thread of the app
#[cfg(target_os = "android")]
static QUEUE: std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<(String, Value)>> = std::sync::OnceLock::new();

/// Runs a command of the Kotlin plugin; errors are only logged (the player keeps working without the native part)
#[cfg(target_os = "android")]
pub(crate) fn run_plugin(core: &Arc<Core>, cmd: &str, payload: Value) {
    run(core, cmd, payload)
}
#[cfg(target_os = "android")]
fn run(core: &Arc<Core>, cmd: &str, payload: Value) {
    let tx = QUEUE.get_or_init(|| {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(String, Value)>();
        let app = core.app.clone();
        tauri::async_runtime::spawn(async move {
            use tauri::Manager;
            while let Some((cmd, payload)) = rx.recv().await {
                if let Some(n) = app.try_state::<Native>()
                    && let Err(e) = n.0.run_mobile_plugin_async::<Value>(&cmd, payload).await
                {
                    eprintln!("Android plugin '{cmd}': {e}");
                }
            }
        });
        tx
    });
    let _ = tx.send((cmd.to_string(), payload));
}

/// Connects the native part with the core after the start: a channel for the buttons (→ event 'media:remote') and the first library
pub fn start(core: &Arc<Core>) {
    #[cfg(target_os = "android")]
    {
        let c = core.clone();
        let ch = tauri::ipc::Channel::<Value>::new(move |body| {
            if let Ok(v) = body.deserialize::<Value>() {
                // (a quick action of the app icon is also kept until the UI picks it up, see shortcuts.rs)
                if v["action"] == "shortcut" {
                    crate::shortcuts::arrived(&v);
                }
                c.emit("media:remote", v);
            }
            Ok(())
        });
        run(core, "listen", json!({ "channel": ch }));
        let c = core.clone();
        tauri::async_runtime::spawn(async move { library(&c).await });
    }
    // iOS (since 3.5.4): CarPlay - the callback for its actions and the first lists (see carplay.rs)
    #[cfg(target_os = "ios")]
    {
        crate::carplay::start(core);
        crate::shortcuts::install();
        let c = core.clone();
        tauri::async_runtime::spawn(async move { library(&c).await });
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let _ = core;
}

/// Notification of a due reminder with a 'Play' button (since 3.5.5, see AppExtras.kt): { id, title, body, play, channel }. Returns
/// false where there is none (desktop, iOS) - the UI then shows a plain notification.
pub fn remind(core: &Arc<Core>, v: Value) -> bool {
    #[cfg(target_os = "android")]
    {
        run(core, "remind", v);
        true
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (core, v);
        false
    }
}

/// Picture in picture (since 3.5.5, Android): the window of the program becomes a small window in front of other apps (see
/// MediaPlugin.pip); { w, h } is the aspect ratio of the video. Elsewhere the UI uses the picture in picture of the WebView.
pub fn pip(core: &Arc<Core>, v: Value) {
    #[cfg(target_os = "android")]
    run(core, "pip", v);
    #[cfg(not(target_os = "android"))]
    let _ = (core, v);
}

/// Multicast reception on (search for Chromecast devices) or off again (it costs battery). On the desktop nothing is needed.
pub fn multicast(core: &Arc<Core>, on: bool) {
    #[cfg(target_os = "android")]
    run(core, "multicast", json!({ "on": on }));
    #[cfg(not(target_os = "android"))]
    let _ = (core, on);
}

/// Shake detection on (sleep timer running and setting 'sleepShake' on) or off; a shake arrives in the UI as the action 'shake' of
/// 'media:remote'. On the desktop nothing happens.
pub fn shake(core: &Arc<Core>, on: bool) {
    #[cfg(target_os = "android")]
    run(core, "shake", json!({ "on": on }));
    #[cfg(not(target_os = "android"))]
    let _ = (core, on);
}

/// Copies a file: `from` and `to` are each a path or a content:// address of Android (files chosen in the system's file dialogs, see
/// platform::pick_file and platform::save_bytes). Only the native part can open content:// addresses (through Android's ContentResolver).
/// Unlike the other commands this one waits for the result.
pub async fn copy_file(core: &Arc<Core>, from: &str, to: &str) -> anyhow::Result<()> {
    #[cfg(target_os = "android")]
    {
        use tauri::Manager;
        let n = core.app.try_state::<Native>().ok_or_else(|| anyhow::anyhow!("the native part is not available"))?;
        n.0.run_mobile_plugin_async::<Value>("copyFile", json!({ "from": from, "to": to })).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = core;
        tokio::fs::copy(from, to).await?;
        Ok(())
    }
}

/// The player state from the UI: { playing, id, title, show, art, position, duration, rate, hasNext, labels: {play, pause, back,
/// forward, next, upNext, continue, latest, nothing} }. 'art' is the address of the cover on the web (the native part loads it itself).
/// The labels come from the UI's translations, so that the native part needs no translations of its own.
pub fn state(core: &Arc<Core>, v: Value) {
    #[cfg(target_os = "android")]
    run(core, "state", v);
    // (iOS: for CarPlay, see carplay.rs)
    #[cfg(target_os = "ios")]
    {
        let _ = core;
        crate::carplay::state(&v);
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let _ = (core, v);
}

/// Sends the lists for Android Auto and CarPlay (iOS, since 3.5.4): Up next (50), Continue listening (20) and the newest episodes of the
/// subscriptions (30)
pub async fn library(core: &Arc<Core>) {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let lists = core
            .db
            .read(|c| {
                let cols = "e.id, e.title, e.duration, e.position, s.title AS show, COALESCE(NULLIF(e.image_big, ''), e.image_url, NULLIF(s.image_big, ''), s.image_url) AS art";
                let queue = crate::db::rows(
                    c,
                    &format!("SELECT {cols} FROM queue q JOIN episodes e ON e.id = q.episode_id JOIN shows s ON s.id = e.show_id ORDER BY q.ord LIMIT 50"),
                    [],
                )?;
                let cont = crate::db::rows(
                    c,
                    &format!("SELECT {cols} FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.position > 5 AND e.played = 0 ORDER BY e.last_played DESC LIMIT 20"),
                    [],
                )?;
                let latest = crate::db::rows(
                    c,
                    &format!("SELECT {cols} FROM episodes e JOIN shows s ON s.id = e.show_id WHERE s.subscribed = 1 AND e.played = 0 ORDER BY e.pub_date DESC LIMIT 30"),
                    [],
                )?;
                Ok(json!({ "queue": queue, "continue": cont, "latest": latest }))
            })
            .await;
        match lists {
            #[cfg(target_os = "android")]
            Ok(v) => run(core, "library", v),
            #[cfg(target_os = "ios")]
            Ok(v) => crate::carplay::library(&v),
            Err(e) => eprintln!("library for the car: {e}"),
        }
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let _ = core;
}

/// Called with the kinds of every data change (see Core::data_changed): the lists for Android Auto are renewed when something in them
/// may have changed
pub fn data_changed(core: &Arc<Core>, kinds: &[String]) {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    if kinds.iter().any(|k| matches!(k.as_str(), "queue" | "eps" | "shows" | "feeds" | "all" | "sync")) {
        let c = core.clone();
        tauri::async_runtime::spawn(async move { library(&c).await });
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let _ = (core, kinds);
}
