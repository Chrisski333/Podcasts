//! Update notice: looks for a newer version among the releases of the GitHub repository UPDATE_REPO (the build publishes every version
//! there, see .github/workflows/build.yml): automatically some seconds after the start and then once a day (setting updateCheck), and on
//! request ('Check now' in the settings). Only the public release information is requested - nothing about the user is sent. A newer
//! version is passed to the UI ('update:state'), which shows a notice with a link to the release page; nothing is downloaded or installed.
//! Result: { state: 'new' | 'current' | 'error', version, url, error }.

use crate::core::{Core, UPDATE_REPO, lock, now_ms};
use serde_json::{Value, json};
use std::sync::Arc;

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
            json!({ "state": state, "version": version, "url": page })
        }
        Err(e) => json!({ "state": "error", "error": e.to_string() }),
    };
    lock(&core.misc).update_info = Some(info.clone());
    if info["state"] == "new" {
        core.emit("update:state", info.clone());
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
