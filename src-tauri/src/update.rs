//! Updates: looks for a newer version among the releases of the GitHub repository UPDATE_REPO (the build publishes every version there,
//! see .github/workflows/build.yml): automatically some seconds after the start and then once a day (setting updateCheck), and on request
//! ('Check now' in the settings). Only the public release information is requested - nothing about the user is sent.
//!
//! Automatic updates (since 3.2.0, desktop only, with Tauri's updater plugin): the build signs every package with the update key (secret
//! TAURI_SIGNING_PRIVATE_KEY) and publishes latest.json (versions, addresses and signatures per platform) in the release; the public key
//! is built into the program (PUBKEY, from the repository variable TAURI_UPDATER_PUBKEY). If a newer version exists and this installation
//! can update itself (can_install), the package is downloaded in the background (setting updateAuto, on by default) and its signature
//! checked; it is installed when the program quits, or right away with 'Restart and update'. Without the key (e.g. own builds) or for an
//! installation the updater cannot replace (a development build), only the notice with the link to the release page is shown.
//!
//! State for the UI ('update:state'): { state: 'new' | 'current' | 'error' | 'downloading' | 'ready', version, url, error, install
//! (true = can be installed by the program), progress (0..1 while downloading) }.

use crate::core::{Core, UPDATE_REPO, lock, now_ms};
use serde_json::{Value, json};
use std::sync::Arc;

/// Public key of the update signatures (minisign, as written by 'tauri signer generate'), built in from the variable
/// PODCASTS_UPDATER_PUBKEY of the build; None: the program cannot update itself
pub const PUBKEY: Option<&str> = option_env!("PODCASTS_UPDATER_PUBKEY");

/// Can this installation update itself? Only on the desktop, with the built-in key, and only an installed package (installer of
/// Windows, app of macOS, AppImage/.deb/.rpm of Linux - a development build has no package type)
pub fn can_install() -> bool {
    cfg!(desktop) && PUBKEY.is_some_and(|k| !k.trim().is_empty()) && tauri::utils::platform::bundle_type().is_some()
}

/// A downloaded update whose signature was checked, waiting for its installation
#[cfg(desktop)]
static READY: std::sync::Mutex<Option<(tauri_plugin_updater::Update, Vec<u8>)>> = std::sync::Mutex::new(None);
/// A download is running
#[cfg(desktop)]
static DOWNLOADING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Sets the state for the UI and sends it
fn publish(core: &Arc<Core>, info: Value) {
    lock(&core.misc).update_info = Some(info.clone());
    core.emit("update:state", info);
}

/// Asks the update address (latest.json of the newest release) for an update of this installation
#[cfg(desktop)]
async fn find(core: &Arc<Core>) -> anyhow::Result<Option<tauri_plugin_updater::Update>> {
    use tauri_plugin_updater::UpdaterExt;
    let url: url::Url = format!("https://github.com/{UPDATE_REPO}/releases/latest/download/latest.json").parse()?;
    Ok(core.app.updater_builder().endpoints(vec![url])?.build()?.check().await?)
}

/// Downloads the newest version and checks its signature (in the background; progress and result go to the UI). Afterwards it is
/// installed when the program quits (install_on_exit) or with install_now.
pub async fn download(core: &Arc<Core>) {
    #[cfg(desktop)]
    {
        use std::sync::atomic::Ordering;
        if !can_install() || lock(&READY).is_some() || DOWNLOADING.swap(true, Ordering::SeqCst) {
            return;
        }
        let base = lock(&core.misc).update_info.clone().unwrap_or_else(|| json!({}));
        let res = async {
            let Some(up) = find(core).await? else { return Ok::<_, anyhow::Error>(None) };
            let (mut got, mut last) = (0usize, 0.0f64);
            let c2 = core.clone();
            let base2 = base.clone();
            let bytes = up
                .download(
                    move |n, total| {
                        got += n;
                        // (progress to the UI in steps of 5 %)
                        if let Some(t) = total.filter(|t| *t > 0) {
                            let p = got as f64 / t as f64;
                            if p - last >= 0.05 {
                                last = p;
                                let mut v = base2.clone();
                                v["state"] = json!("downloading");
                                v["progress"] = json!(p);
                                publish(&c2, v);
                            }
                        }
                    },
                    || {},
                )
                .await?;
            let version = up.version.clone();
            *lock(&READY) = Some((up, bytes));
            Ok(Some(version))
        }
        .await;
        DOWNLOADING.store(false, Ordering::SeqCst);
        let mut v = base;
        match res {
            Ok(Some(version)) => {
                v["state"] = json!("ready");
                v["version"] = json!(version);
                v["install"] = json!(true);
            }
            Ok(None) => return,
            Err(e) => {
                // (the notice with the link stays; the download is tried again with the next check)
                eprintln!("Update download: {e}");
                v["state"] = json!("new");
                v["error"] = json!(e.to_string());
            }
        }
        v.as_object_mut().map(|o| o.remove("progress"));
        publish(core, v);
    }
    #[cfg(not(desktop))]
    let _ = core;
}

/// 'Restart and update': downloads the update if needed, installs it and starts the program again (on Windows the installer quits the
/// program itself and starts the new version)
pub async fn install_now(core: &Arc<Core>) -> anyhow::Result<()> {
    #[cfg(desktop)]
    {
        if lock(&READY).is_none() {
            download(core).await;
        }
        let Some((up, bytes)) = lock(&READY).take() else { anyhow::bail!("no update") };
        // (the sync files are written first, as when quitting)
        core.sync.flush(core).await;
        // (Windows: the installer quits the program and starts the new version itself; macOS/Linux: the files are replaced, then the
        // program starts again)
        up.restart_after_install(true).install(&bytes)?;
        core.app.restart();
    }
    #[cfg(not(desktop))]
    {
        let _ = core;
        anyhow::bail!("not available")
    }
}

/// Called when the program quits: installs a downloaded update (setting updateAuto), so that the next start runs the new version
pub fn install_on_exit(core: &Arc<Core>) {
    #[cfg(desktop)]
    if core.set().b("updateAuto")
        && let Some((up, bytes)) = lock(&READY).take()
        // (the user quit: the installer of Windows must not start the program again)
        && let Err(e) = up.restart_after_install(false).install(&bytes)
    {
        eprintln!("Update install: {e}");
    }
    #[cfg(not(desktop))]
    let _ = core;
}

/// Compares versions 'x.y.z' (a 'v' in front is ignored): Greater if a is newer
pub fn cmp_version(a: &str, b: &str) -> std::cmp::Ordering {
    let p = |v: &str| -> Vec<i64> {
        let v = v.trim().trim_start_matches(['v', 'V']);
        let mut out: Vec<i64> = v.split('.').map(|x| x.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)).collect();
        out.resize(3, 0);
        out
    };
    p(a)[..3].cmp(&p(b)[..3])
}

/// Checks for a newer version now
pub async fn check(core: &Arc<Core>) -> Value {
    let url = format!("https://api.github.com/repos/{UPDATE_REPO}/releases/latest");
    let info = match crate::util::get_json(core, &url, &[("Accept", "application/vnd.github+json".into())], 15).await {
        Ok(j) => {
            let version = j["tag_name"].as_str().unwrap_or("").trim_start_matches(['v', 'V']).to_string();
            let page = j["html_url"]
                .as_str()
                .filter(|u| u.starts_with("https://github.com/"))
                .map(String::from)
                .unwrap_or_else(|| format!("https://github.com/{UPDATE_REPO}/releases/latest"));
            let state = if cmp_version(&version, &core.version).is_gt() { "new" } else { "current" };
            json!({ "state": state, "version": version, "url": page, "install": state == "new" && can_install() })
        }
        Err(e) => json!({ "state": "error", "error": e.to_string() }),
    };
    // (an update that is downloaded or downloading keeps its state)
    let keep = lock(&core.misc).update_info.as_ref().is_some_and(|v| v["state"] == "ready" || v["state"] == "downloading")
        && info["state"] == "new";
    if keep {
        return lock(&core.misc).update_info.clone().unwrap_or(info);
    }
    lock(&core.misc).update_info = Some(info.clone());
    if info["state"] == "new" {
        core.emit("update:state", info.clone());
        if info["install"] == true && core.set().b("updateAuto") {
            let c = core.clone();
            tauri::async_runtime::spawn(async move { download(&c).await });
        }
    }
    info
}

/// Automatic check (called every minute): once after the start, then once a day
pub async fn tick(core: &Arc<Core>) {
    let (on, last) = {
        let s = core.set();
        (s.b("updateCheck"), s.i("updateLast"))
    };
    if !on || (lock(&core.misc).update_info.is_some() && now_ms() - last < 86_400_000 - 60_000) {
        return;
    }
    core.set_settings(&json!({ "updateLast": now_ms() }), None);
    check(core).await;
}

#[cfg(test)]
mod tests {
    use super::cmp_version;

    #[test]
    fn versions() {
        assert!(cmp_version("v3.0.1", "3.0.0").is_gt());
        assert!(cmp_version("3.0", "3.0.0").is_eq());
        assert!(cmp_version("2.9.9", "3.0.0").is_lt());
        assert!(cmp_version("3.10.0", "3.9.0").is_gt());
    }
}
