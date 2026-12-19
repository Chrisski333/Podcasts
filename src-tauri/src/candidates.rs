//! Folders of the sync services found on this computer, offered as quick choices for the synchronisation across devices in the settings:
//! [{ kind, path, label }]. Looked for:
//!   iCloud Drive  macOS: ~/Library/Mobile Documents/com~apple~CloudDocs; Windows: ~/iCloudDrive
//!   OneDrive      macOS: ~/Library/CloudStorage/OneDrive-*; Windows: the folders in %OneDrive%, %OneDriveConsumer%, %OneDriveCommercial%;
//!                 Linux: ~/OneDrive
//!   Dropbox       the paths in the Dropbox configuration (info.json: personal and business account), ~/Library/CloudStorage/Dropbox*,
//!                 ~/Dropbox
//!   Google Drive  macOS: ~/Library/CloudStorage/GoogleDrive-<account>/<My Drive>; Windows: the drive of 'Google Drive for desktop'
//!                 (<letter>:\My Drive) or its mirrored folder ~/My Drive
//!   Nextcloud, ownCloud and services based on them such as sciebo: the sync folders in the configuration file of their desktop client,
//!                 ~/Library/CloudStorage/<name>-*, ~/Nextcloud, ~/sciebo, ~/ownCloud
//! Every access to a drive letter has a time limit (a disconnected network drive must not block the program).

use regex::Regex;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Display names of the services
fn service_name(kind: &str) -> &'static str {
    match kind {
        "icloud" => "iCloud Drive",
        "onedrive" => "OneDrive",
        "dropbox" => "Dropbox",
        "gdrive" => "Google Drive",
        "nextcloud" => "Nextcloud",
        "sciebo" => "sciebo",
        _ => "ownCloud",
    }
}

/// A found folder: kind, path, detail (account or variant - shown only if a service is found more than once)
struct Found {
    kind: &'static str,
    path: PathBuf,
    detail: String,
}

/// Is `p` a folder? (with a time limit)
async fn is_dir(p: &Path) -> bool {
    tokio::time::timeout(Duration::from_millis(1500), tokio::fs::metadata(p.to_path_buf())).await.ok().and_then(|r| r.ok()).is_some_and(|m| m.is_dir())
}

/// Names of the visible sub folders of a folder
async fn sub_dirs(p: &Path) -> Vec<String> {
    let mut out = vec![];
    let Ok(Ok(mut rd)) = tokio::time::timeout(Duration::from_millis(1500), tokio::fs::read_dir(p.to_path_buf())).await else { return out };
    while let Ok(Some(e)) = rd.next_entry().await {
        let n = e.file_name().to_string_lossy().into_owned();
        if !n.starts_with('.') && e.file_type().await.is_ok_and(|t| t.is_dir()) {
            out.push(n);
        }
    }
    out.sort();
    out
}

/// The root folder of a Google Drive account ('My Drive' - its name depends on the language)
async fn gdrive_root(base: &Path) -> Option<PathBuf> {
    let ds = sub_dirs(base).await;
    let my = Regex::new(r"(?i)^(My Drive|Meine Ablage)$").unwrap();
    let other = Regex::new(r"(?i)shared drives|geteilte ablagen|computers|computer").unwrap();
    ds.iter().find(|n| my.is_match(n)).or_else(|| ds.iter().find(|n| !other.is_match(n))).map(|n| base.join(n))
}

/// Sync folders of a Nextcloud/ownCloud/sciebo desktop client from its configuration file (lines like
/// 0\Folders\1\localPath=/home/x/Nextcloud/)
async fn client_folders(file: &Path) -> Vec<String> {
    let Ok(t) = tokio::fs::read_to_string(file).await else { return vec![] };
    let re = Regex::new(r"(?m)^\d+\\Folders(?:WithPlaceholders)?\\\d+\\localPath=(.+)$").unwrap();
    re.captures_iter(&t).map(|m| m[1].trim().to_string()).collect()
}

/// Kind of a Nextcloud-like service by name
fn cloud_kind(name: &str, fallback: &'static str) -> &'static str {
    let l = name.to_lowercase();
    if l.contains("sciebo") {
        "sciebo"
    } else if l.contains("owncloud") {
        "owncloud"
    } else if l.contains("nextcloud") {
        "nextcloud"
    } else {
        fallback
    }
}

/// Finds the folders (see the top of this file)
pub async fn find() -> Vec<Value> {
    let Some(home) = std::env::home_dir() else { return vec![] };
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut found: Vec<Found> = vec![];
    macro_rules! add {
        ($kind:expr, $p:expr, $detail:expr) => {{
            let p: PathBuf = $p;
            if is_dir(&p).await {
                found.push(Found { kind: $kind, path: std::path::absolute(&p).unwrap_or(p), detail: $detail.to_string() });
            }
        }};
    }
    // Dropbox: info.json names the folders of the personal and the business account
    let mut infos = vec![home.join(".dropbox").join("info.json")];
    infos.extend(env("APPDATA").map(|d| d.join("Dropbox").join("info.json")));
    infos.extend(env("LOCALAPPDATA").map(|d| d.join("Dropbox").join("info.json")));
    for f in infos {
        if let Ok(t) = tokio::fs::read_to_string(&f).await
            && let Ok(j) = serde_json::from_str::<Value>(&t)
        {
            for k in ["personal", "business"] {
                if let Some(p) = j[k]["path"].as_str() {
                    add!("dropbox", PathBuf::from(p), if k == "business" { "Business" } else { "" });
                }
            }
        }
    }
    // Configuration folders of the Nextcloud/ownCloud/sciebo clients
    let cfg_dirs: Vec<PathBuf> = if cfg!(windows) {
        [env("APPDATA"), env("LOCALAPPDATA")].into_iter().flatten().collect()
    } else if cfg!(target_os = "macos") {
        vec![home.join("Library/Preferences"), home.join("Library/Application Support")]
    } else {
        vec![home.join(".config")]
    };
    for base in &cfg_dirs {
        for (dir, file, kind) in [("Nextcloud", "nextcloud.cfg", "nextcloud"), ("sciebo", "sciebo.cfg", "sciebo"), ("ownCloud", "owncloud.cfg", "owncloud")] {
            for p in client_folders(&base.join(dir).join(file)).await {
                add!(cloud_kind(&p, kind), PathBuf::from(&p), "");
            }
        }
    }
    if cfg!(target_os = "macos") {
        add!("icloud", home.join("Library/Mobile Documents/com~apple~CloudDocs"), "");
        // Services with a File Provider extension appear in ~/Library/CloudStorage as '<Service>-<account>'
        let cs = home.join("Library/CloudStorage");
        for n in sub_dirs(&cs).await {
            let detail = n.split_once('-').map(|x| x.1.to_string()).unwrap_or_default();
            let l = n.to_lowercase();
            if l.starts_with("onedrive") {
                add!("onedrive", cs.join(&n), detail);
            } else if l.starts_with("dropbox") {
                add!("dropbox", cs.join(&n), detail);
            } else if l.starts_with("googledrive") {
                if let Some(r) = gdrive_root(&cs.join(&n)).await {
                    add!("gdrive", r, detail);
                }
            } else if l.starts_with("nextcloud") || l.starts_with("owncloud") || l.starts_with("sciebo") {
                add!(cloud_kind(&n, "nextcloud"), cs.join(&n), detail);
            }
        }
    } else if cfg!(windows) {
        add!("icloud", home.join("iCloudDrive"), "");
        for (k, d) in [("OneDrive", ""), ("OneDriveConsumer", ""), ("OneDriveCommercial", "Business")] {
            if let Some(p) = env(k) {
                add!("onedrive", p, d);
            }
        }
        // Google Drive for desktop: a drive (usually G:) with the folder 'My Drive', or a mirrored folder in the user folder
        let my = Regex::new(r"(?i)^(My Drive|Meine Ablage)$").unwrap();
        for l in 'D'..='Z' {
            let root = PathBuf::from(format!("{l}:\\"));
            if let Ok(Some(r)) = tokio::time::timeout(Duration::from_millis(1500), gdrive_root(&root)).await
                && r.file_name().is_some_and(|n| my.is_match(&n.to_string_lossy()))
            {
                add!("gdrive", r, format!("{l}:"));
            }
        }
        add!("gdrive", home.join("My Drive"), "");
        add!("gdrive", home.join("Google Drive"), "");
    } else {
        add!("onedrive", home.join("OneDrive"), "");
    }
    // Default folders of Dropbox and the Nextcloud family
    add!("dropbox", home.join("Dropbox"), "");
    for (n, kind) in [("Nextcloud", "nextcloud"), ("sciebo", "sciebo"), ("ownCloud", "owncloud")] {
        add!(kind, home.join(n), "");
    }
    // Without duplicates (the same folder found twice); the account is named only if a service occurs more than once
    let mut out: Vec<Found> = vec![];
    for c in found {
        let key = c.path.to_string_lossy().to_lowercase();
        if !out.iter().any(|o| o.path.to_string_lossy().to_lowercase() == key) {
            out.push(c);
        }
    }
    out.iter()
        .map(|c| {
            let same = out.iter().filter(|o| o.kind == c.kind).count() > 1;
            let base = c.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let detail = if !c.detail.is_empty() { c.detail.clone() } else if base != service_name(c.kind) { base } else { String::new() };
            let label = if same && !detail.is_empty() { format!("{} ({detail})", service_name(c.kind)) } else { service_name(c.kind).to_string() };
            json!({ "kind": c.kind, "path": c.path.to_string_lossy(), "label": label })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn kinds() {
        assert_eq!(super::cloud_kind("/home/x/sciebo", "nextcloud"), "sciebo");
        assert_eq!(super::cloud_kind("/home/x/Cloud", "owncloud"), "owncloud");
    }
}
