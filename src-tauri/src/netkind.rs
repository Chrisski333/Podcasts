//! Kind of the current internet connection, for the setting 'automatic downloads not over mobile, tethering or metered connections'.
//! connection_kind() -> 'free' (Wi-Fi or cable), 'metered' (mobile network, tethering, iPhone hotspot or a connection marked as metered in
//! the system) or 'unknown' (could not be determined - then downloads are allowed). The result is kept for one minute.
//!   Windows: the connection profile of the system (cost type 'Fixed'/'Variable' = metered, mobile broadband = metered), via PowerShell
//!   macOS:   the hardware port of the default route ('iPhone USB', 'Bluetooth PAN' = tethering)
//!   Linux:   NetworkManager (connection marked as metered, mobile broadband) or the driver of the interface (USB tethering, wwan)
//!   All:     the gateway 172.20.10.1 is the one of an iPhone personal hotspot (also over Wi-Fi)

use std::sync::Mutex;
use std::time::{Duration, Instant};

const IPHONE_HOTSPOT: &str = "172.20.10.1";

/// Output of a command (empty on errors or after the time limit)
async fn sh(cmd: &str, args: &[&str], secs: u64) -> String {
    let mut c = tokio::process::Command::new(cmd);
    c.args(args).kill_on_drop(true).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: no console window flashes up
        c.creation_flags(0x0800_0000);
    }
    match tokio::time::timeout(Duration::from_secs(secs), c.output()).await {
        Ok(Ok(o)) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => String::new(),
    }
}

/// The word after `key` in a text ('dev wlan0' -> 'wlan0')
#[cfg_attr(any(target_os = "windows", target_os = "macos"), allow(dead_code))]
fn word_after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut it = text.split_whitespace();
    while let Some(w) = it.next() {
        if w == key {
            return it.next();
        }
    }
    None
}

#[cfg(target_os = "windows")]
async fn detect() -> &'static str {
    let ps = "$p=[Windows.Networking.Connectivity.NetworkInformation,Windows.Networking.Connectivity,ContentType=WindowsRuntime]::GetInternetConnectionProfile();\
              if($p){$c=$p.GetConnectionCost();Write-Output ([string]$c.NetworkCostType+'|'+[string]$p.IsWwanConnectionProfile)}\
              ;(Get-NetRoute -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue | Sort-Object RouteMetric | Select-Object -First 1).NextHop";
    let out = sh("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", ps], 8).await;
    let lines: Vec<&str> = out.trim().lines().collect();
    if lines.iter().any(|l| l.trim() == IPHONE_HOTSPOT) {
        return "metered";
    }
    let Some((cost, wwan)) = lines.first().and_then(|l| l.trim().split_once('|')) else { return "unknown" };
    if wwan.eq_ignore_ascii_case("true") || cost.eq_ignore_ascii_case("fixed") || cost.eq_ignore_ascii_case("variable") {
        return "metered";
    }
    if cost.eq_ignore_ascii_case("unrestricted") { "free" } else { "unknown" }
}

#[cfg(target_os = "macos")]
async fn detect() -> &'static str {
    let r = sh("/sbin/route", &["-n", "get", "default"], 5).await;
    let dev = r.lines().find_map(|l| l.trim().strip_prefix("interface:")).map(|s| s.trim().to_string());
    let gw = r.lines().find_map(|l| l.trim().strip_prefix("gateway:")).map(|s| s.trim().to_string());
    if gw.as_deref() == Some(IPHONE_HOTSPOT) {
        return "metered";
    }
    let Some(dev) = dev else { return "unknown" };
    let ports = sh("/usr/sbin/networksetup", &["-listallhardwareports"], 5).await;
    for block in ports.split("\n\n") {
        if block.lines().any(|l| l.trim() == format!("Device: {dev}")) {
            let port = block.lines().find_map(|l| l.trim().strip_prefix("Hardware Port:")).unwrap_or("").to_lowercase();
            if ["iphone", "ipad", "bluetooth", "modem", "wwan"].iter().any(|k| port.contains(k)) {
                return "metered";
            }
            return "free";
        }
    }
    if dev.starts_with("utun") || dev.starts_with("ppp") { "unknown" } else { "free" }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
async fn detect() -> &'static str {
    let r = sh("ip", &["route", "show", "default"], 5).await;
    if word_after(&r, "via") == Some(IPHONE_HOTSPOT) {
        return "metered";
    }
    let Some(dev) = word_after(&r, "dev").map(String::from) else { return "unknown" };
    if !dev.chars().all(|c| c.is_alphanumeric() || "._@-".contains(c)) {
        return "unknown";
    }
    let nm = sh("nmcli", &["-t", "-g", "GENERAL.TYPE,GENERAL.METERED", "device", "show", &dev], 5).await;
    if !nm.is_empty() {
        let mut l = nm.trim().lines();
        let (kind, metered) = (l.next().unwrap_or("").to_lowercase(), l.next().unwrap_or("").to_lowercase());
        if metered.starts_with("yes") || ["gsm", "cdma", "wwan", "modem", "bluetooth"].iter().any(|k| kind.contains(k)) {
            return "metered";
        }
    }
    if dev.starts_with("ww") {
        return "metered";
    }
    const TETHER_DRIVERS: [&str; 9] =
        ["rndis_host", "cdc_ether", "cdc_ncm", "cdc_mbim", "qmi_wwan", "ipheth", "huawei_cdc_ncm", "option", "sierra_net"];
    if let Ok(link) = std::fs::read_link(format!("/sys/class/net/{dev}/device/driver"))
        && let Some(name) = link.file_name().and_then(|n| n.to_str())
            && TETHER_DRIVERS.contains(&name) {
                return "metered";
            }
    "free"
}

static CACHE: Mutex<Option<(Instant, &'static str)>> = Mutex::new(None);

/// Kind of the current connection (see the top of this file), kept for one minute
pub async fn connection_kind() -> &'static str {
    if let Some((t, v)) = *CACHE.lock().unwrap_or_else(|e| e.into_inner())
        && t.elapsed() < Duration::from_secs(60) {
            return v;
        }
    let v = detect().await;
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v));
    v
}
