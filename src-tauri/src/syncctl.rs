//! Control of the three kinds of synchronisation: through a folder (sync.rs with a folder store), through WordPress (sync.rs with the store
//! of wpsync.rs) and through a gpodder server (gpodder.rs). Here: the configuration from the settings, the secrets in the key store
//! (secrets.rs), the state for the UI and the reactions to values taken over from other devices.

use crate::core::{Core, lock};
use crate::gpodder::{GpCfg, Gpodder};
use crate::sync::{Cfg, Engine, Store, folder_store};
use crate::wpsync::{WpCfg, WpStore};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The files go into this sub folder of the chosen folder (unless the chosen folder is that sub folder already)
pub const SYNC_SUB: &str = "Mediaverse Podcasts Sync";

pub struct SyncCtl {
    pub folder: Arc<Engine>,
    pub wp: Arc<Engine>,
    pub gp: Gpodder,
    /// Registration code of the WordPress synchronisation while waiting for it: (code, expiry in ms)
    wp_code: Mutex<Option<(String, i64)>>,
    /// The quick choices found last: only these paths may be chosen without the folder dialog
    last_candidates: Mutex<Vec<String>>,
}

impl Default for SyncCtl {
    fn default() -> Self {
        SyncCtl {
            folder: Arc::new(Engine::new("sync:status")),
            wp: Arc::new(Engine::new("wp:status")),
            gp: Gpodder::default(),
            wp_code: Mutex::new(None),
            last_candidates: Mutex::new(vec![]),
        }
    }
}

impl SyncCtl {
    /* ---------- Configuration ---------- */

    /// Configuration of the folder synchronisation from the settings (None = off)
    fn folder_setup(&self, core: &Arc<Core>) -> Option<(Cfg, Store)> {
        let (dir, id, settings) = {
            let s = core.set();
            (s.s("syncDir"), s.s("deviceId"), s.sync_data())
        };
        if dir.is_empty() {
            return None;
        }
        let cfg = Cfg { device_id: id.clone(), device_name: core.host_name(), version: core.version.clone(), settings, info: json!({}) };
        Some((cfg, folder_store(PathBuf::from(dir), &id)))
    }

    /// The secret of the WordPress synchronisation { priv, pub, enc } (None if there is none or it cannot be read any more)
    fn wp_secret(core: &Arc<Core>) -> Option<Value> {
        let v = core.set().s("wpSecret");
        serde_json::from_str(&crate::secrets::open(&v)).ok()
    }

    /// Configuration of the WordPress synchronisation from the settings (None = off)
    fn wp_cfg(&self, core: &Arc<Core>) -> Option<WpCfg> {
        let (url, user, id) = {
            let s = core.set();
            (s.s("wpUrl"), s.s("wpUser"), s.s("deviceId"))
        };
        if url.is_empty() || user.is_empty() {
            return None;
        }
        WpCfg::new(&url, &user, &id, &Self::wp_secret(core)?)
    }

    /// true if the synchronisation through WordPress is set up
    pub fn wp_configured(&self, core: &Arc<Core>) -> bool {
        self.wp_cfg(core).is_some()
    }

    /// true if a synchronisation across devices (folder or WordPress) is on
    pub fn active(&self, core: &Arc<Core>) -> bool {
        !core.set().s("syncDir").is_empty() || !core.set().s("wpSecret").is_empty()
    }

    async fn configure_folder(&self, core: &Arc<Core>) {
        let setup = self.folder_setup(core);
        self.folder.configure(core, setup).await;
    }

    async fn configure_wp(&self, core: &Arc<Core>) {
        let setup = self.wp_cfg(core).map(|w| {
            let info = json!({ "base": w.base, "user": w.user });
            let cfg = Cfg { device_id: w.device_id.clone(), device_name: core.host_name(), version: core.version.clone(), settings: core.set().sync_data(), info };
            (cfg, Store::Wp(Box::new(WpStore::new(core.clone(), w))))
        });
        if setup.is_none() {
            *lock(&self.wp_code) = None;
        }
        self.wp.configure(core, setup).await;
    }

    /// Configuration of the gpodder synchronisation from the settings (None = off). The device id identifies the program on the server
    /// (gpodder.net lists it as a device).
    fn gp_cfg(core: &Arc<Core>) -> Option<GpCfg> {
        let s = core.set();
        let (service, server, user, pass) = (s.s("gpService"), s.s("gpServer"), s.s("gpUser"), s.s("gpPass"));
        if service.is_empty() || user.is_empty() || pass.is_empty() || (service == "nextcloud" && server.is_empty()) {
            return None;
        }
        let id = s.s("deviceId");
        drop(s);
        Some(GpCfg {
            service,
            server,
            user,
            pass: crate::secrets::open(&pass),
            device_id: format!("podcasts-{}", &id[..id.len().min(8)]),
            device_name: format!("Podcasts ({})", core.host_name()),
        })
    }

    /// Starts the synchronisation set up in the settings (at program start)
    pub async fn start(&self, core: &Arc<Core>) {
        self.configure_folder(core).await;
        self.configure_wp(core).await;
        self.gp.configure(core, Self::gp_cfg(core), false).await;
    }

    /* ---------- Events of the engines ---------- */

    /// A new state of an engine: passed on to the UI (the WordPress state together with the registration code while waiting for it)
    pub fn status_changed(&self, core: &Arc<Core>, event: &str, st: &Value) {
        if event == "wp:status" {
            // (the code is no longer needed once the device is active or was removed; 'unknown' - not checked yet - keeps it)
            if st["state"].as_str().is_some_and(|s| s != "pending" && s != "unknown") {
                *lock(&self.wp_code) = None;
            }
            core.emit(event, self.wp_public());
        } else {
            core.emit(event, st.clone());
        }
    }

    /// State of the WordPress synchronisation for the UI: the state of the engine and the registration code while waiting for it
    pub fn wp_public(&self) -> Value {
        let mut st = self.wp.status();
        let code = lock(&self.wp_code).clone().filter(|(_, exp)| *exp > crate::core::now_ms());
        st["code"] = match code {
            Some((c, e)) => json!({ "code": c, "expires": e }),
            None => Value::Null,
        };
        st
    }

    /// Values of other devices were taken over: reload the views; downloads of episodes that became played may be deleted (setting
    /// 'delete after playing'); the UI updates the position of the loaded episode (see 'sync:applied' in app.js)
    pub async fn applied(&self, core: &Arc<Core>, eps: Vec<i64>, played: Vec<i64>) {
        for id in played {
            crate::downloads::auto_delete_after_play(core, id).await;
        }
        core.data_changed("sync");
        core.emit("sync:applied", json!({ "eps": eps }));
    }

    /// Settings of another device that are newer than the ones here: taken over with their time stamps and passed on to the UI
    /// ('settings:changed')
    pub fn take_settings(&self, core: &Arc<Core>, values: Value, ts: Map<String, Value>) {
        if !core.set().b("syncSettings") {
            return;
        }
        core.set_settings(&values, Some(&ts));
        crate::platform::apply_theme(core);
        crate::downloads::pump(core);
        core.emit("settings:changed", core.public_settings());
    }

    /// The synchronised settings changed (or their synchronisation was switched on/off): passed on to both engines
    pub fn settings_changed(&self, core: &Arc<Core>, data: Option<Value>) {
        let (f, w) = (self.folder.clone(), self.wp.clone());
        let _ = core;
        tauri::async_runtime::spawn(async move {
            f.set_settings(data.clone()).await;
            w.set_settings(data).await;
        });
    }

    /// After a full update new episodes may be known: values of other devices may become applicable; gpodder actions for episodes that
    /// were not known yet
    pub async fn after_refresh(&self, core: &Arc<Core>) {
        self.folder.after_refresh(core).await;
        self.wp.after_refresh(core).await;
        if self.gp.status()["on"] == true {
            self.gp.run(core).await;
        }
    }

    /// Writes the own files now (before quitting; at most 3 seconds)
    pub async fn flush(&self, core: &Arc<Core>) {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            self.folder.flush(core).await;
            self.wp.flush(core).await;
        })
        .await;
    }

    /* ---------- Commands of the UI: folder ---------- */

    /// Quick choices of folders (see candidates.rs)
    pub async fn candidates(&self) -> Value {
        let list = crate::candidates::find().await;
        *lock(&self.last_candidates) = list.iter().filter_map(|c| c["path"].as_str().map(String::from)).collect();
        json!(list)
    }

    /// Switches the synchronisation to the folder `dir` (its sub folder SYNC_SUB); the folder must be writable
    pub async fn use_dir(&self, core: &Arc<Core>, dir: &Path) -> Value {
        let d = if dir.file_name().is_some_and(|n| n == SYNC_SUB) { dir.to_path_buf() } else { dir.join(SYNC_SUB) };
        if let Err(e) = std::fs::create_dir_all(&d) {
            return json!({ "error": if e.kind() == std::io::ErrorKind::PermissionDenied { "EACCES".to_string() } else { e.to_string() } });
        }
        if !crate::util::writable(&d) {
            return json!({ "error": "EACCES" });
        }
        core.set_settings(&json!({ "syncDir": d.to_string_lossy() }), None);
        self.configure_folder(core).await;
        json!({ "settings": core.public_settings() })
    }

    /// Chooses the folder: the path of a quick choice, or via the folder dialog
    pub async fn choose(&self, core: &Arc<Core>, p: &Value, title: &str) -> Value {
        if let Some(p) = p.as_str()
            && lock(&self.last_candidates).iter().any(|c| c == p)
        {
            return self.use_dir(core, Path::new(p)).await;
        }
        let start = {
            let d = core.set().s("syncDir");
            if !d.is_empty() { Some(PathBuf::from(d)) } else { lock(&self.last_candidates).first().map(PathBuf::from).or_else(std::env::home_dir) }
        };
        match crate::platform::pick_folder(core, title, start).await {
            Some(d) => self.use_dir(core, &d).await,
            None => json!({ "canceled": true }),
        }
    }

    pub async fn folder_off(&self, core: &Arc<Core>) -> Value {
        core.set_settings(&json!({ "syncDir": "" }), None);
        self.configure_folder(core).await;
        core.public_settings()
    }

    pub async fn folder_now(&self, core: &Arc<Core>) -> Value {
        self.folder.now(core).await
    }

    /* ---------- Commands of the UI: gpodder ---------- */

    /// New account data from the settings (p = { service, server, user, pass }; pass missing = keep the stored password). Another server or
    /// user starts the synchronisation anew (first synchronisation: the lists are joined). Returns the state after a first round.
    pub async fn gp_set(&self, core: &Arc<Core>, p: &Value) -> Value {
        let before = {
            let s = core.set();
            format!("{}|{}|{}", s.s("gpService"), s.s("gpServer"), s.s("gpUser"))
        };
        let service = p["service"].as_str().unwrap_or("").to_string();
        let mut patch = json!({
            "gpService": service, "gpServer": p["server"].as_str().unwrap_or("").trim().trim_end_matches('/'), "gpUser": p["user"].as_str().unwrap_or(""),
        });
        let new_pass = p["pass"].as_str().filter(|x| !x.is_empty());
        let old_pass = core.set().s("gpPass");
        if let Some(pw) = new_pass {
            crate::secrets::remove(&old_pass);
            patch["gpPass"] = json!(crate::secrets::seal("gpodder", pw));
        }
        if service.is_empty() {
            crate::secrets::remove(&old_pass);
            patch["gpPass"] = json!("");
        }
        core.set_settings(&patch, None);
        let after = {
            let s = core.set();
            format!("{}|{}|{}", s.s("gpService"), s.s("gpServer"), s.s("gpUser"))
        };
        let reset = before != after || new_pass.is_some();
        let cfg = Self::gp_cfg(core);
        let on = cfg.is_some();
        self.gp.configure(core, cfg, reset).await;
        let status = if on { self.gp.run(core).await } else { json!({ "on": false }) };
        json!({ "status": status, "settings": core.public_settings() })
    }

    /* ---------- Commands of the UI: WordPress ---------- */

    /// Registers this device (p = { url, user, password }). Answer: { status, settings } with the code, or { error } (code of wpsync.rs /
    /// the plugin). The password is not stored: only the keys derived from it.
    pub async fn wp_connect(&self, core: &Arc<Core>, p: &Value) -> Value {
        let r = crate::wpsync::register(core, p["url"].as_str().unwrap_or(""), p["user"].as_str().unwrap_or("").trim(), p["password"].as_str().unwrap_or("")).await;
        match r {
            Ok(r) => {
                crate::secrets::remove(&core.set().s("wpSecret"));
                let sealed = crate::secrets::seal("wordpress", &r.secret.to_string());
                core.set_settings(&json!({ "wpUrl": r.base, "wpUser": r.user, "wpSecret": sealed }), None);
                *lock(&self.wp_code) = Some((r.code, r.expires));
                self.configure_wp(core).await;
                json!({ "status": self.wp_public(), "settings": core.public_settings() })
            }
            Err(e) => json!({ "error": e.code }),
        }
    }

    /// New password (it was changed in WordPress): the device proves it and keeps the new key of the data
    pub async fn wp_repass(&self, core: &Arc<Core>, password: &str) -> Value {
        let pw = password.to_string();
        let r = self.wp.with_wp(async move |w: &mut WpStore| w.repass(&pw).await).await;
        match r {
            Some(Ok(enc)) => {
                if let Some(mut sec) = Self::wp_secret(core) {
                    sec["enc"] = json!(enc);
                    let old = core.set().s("wpSecret");
                    crate::secrets::remove(&old);
                    core.set_settings(&json!({ "wpSecret": crate::secrets::seal("wordpress", &sec.to_string()) }), None);
                }
                self.wp.now(core).await;
                json!({ "status": self.wp_public() })
            }
            Some(Err(e)) => json!({ "error": e.code }),
            None => json!({ "error": "off" }),
        }
    }

    /// Switches the synchronisation through WordPress off; the device leaves (it is removed from the list in WordPress)
    pub async fn wp_off(&self, core: &Arc<Core>) -> Value {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), self.wp.with_wp(async |w: &mut WpStore| w.leave().await)).await;
        crate::secrets::remove(&core.set().s("wpSecret"));
        core.set_settings(&json!({ "wpUrl": "", "wpUser": "", "wpSecret": "" }), None);
        self.configure_wp(core).await;
        json!({ "status": self.wp_public(), "settings": core.public_settings() })
    }

    pub async fn wp_now(&self, core: &Arc<Core>) -> Value {
        if self.wp_cfg(core).is_some() {
            self.wp.now(core).await;
        }
        self.wp_public()
    }
}
