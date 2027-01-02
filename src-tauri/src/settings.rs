//! Settings of the program (settings.json in the data folder).
//!
//! The settings are kept as a JSON object in memory; every value that comes in (from the UI, from the file or from another device through
//! the synchronisation) is validated individually by [`Settings::apply`] - invalid values are ignored. The synchronised settings (see
//! [`SYNCED`]) carry the time of their last change (setTs), so that the synchronisation across devices can take over the newest value of
//! every setting.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Supported UI languages (codes as in ui/i18n-*.js)
pub const LANGS: [&str; 15] = ["de", "en", "cs", "cy", "da", "fr", "ga", "it", "nl", "no", "pl", "pt", "sk", "sv", "es"];
/// Selectable color schemes (the actual colors are in ui/styles.css); 'petrol' = the colors of the app icon
pub const ACCENTS: [&str; 8] = ["petrol", "red", "orange", "green", "blue", "purple", "pink", "gray"];
/// Update intervals: name -> milliseconds ('never' = 0 = no automatic update)
pub fn interval_ms(k: &str) -> Option<i64> {
    Some(match k {
        "never" => 0,
        "1h" => 3_600_000,
        "6h" => 6 * 3_600_000,
        "12h" => 12 * 3_600_000,
        "1d" => 86_400_000,
        "1w" => 7 * 86_400_000,
        _ => return None,
    })
}
/// Periods of the 'Latest episodes' view: only episodes published within this period are shown. 'refresh' (-1) = published since the update
/// before the last full update (i.e. the episodes the last update brought), 'all' (0) = no time limit. The value is the length in ms.
pub fn latest_range_ms(k: &str) -> Option<i64> {
    Some(match k {
        "refresh" => -1,
        "24h" => 86_400_000,
        "48h" => 2 * 86_400_000,
        "7d" => 7 * 86_400_000,
        "14d" => 14 * 86_400_000,
        "1m" => 30 * 86_400_000,
        "all" => 0,
        _ => return None,
    })
}
/// Allowed skip distances (seconds) of the forward/back buttons
const SKIPS: [i64; 8] = [5, 10, 15, 30, 45, 60, 90, 120];
/// Views that can be shown at program start
const START_VIEWS: [&str; 11] = ["nowplaying", "home", "discover", "shows", "latest", "playlists", "saved", "favorites", "downloads", "history", "transcripts"];
/// Allowed highest numbers of episodes in 'Up next' for putting new episodes there by themselves (0 = no limit)
pub const QUEUE_MAX: [i64; 7] = [0, 10, 25, 50, 100, 200, 500];
/// Allowed values of the download rules: days after playing, downloads per podcast, storage limit in GB
pub const DL_DAYS: [i64; 6] = [0, 1, 3, 7, 14, 30];
pub const DL_KEEP: [i64; 7] = [0, 1, 2, 3, 5, 10, 20];
const DL_GB: [i64; 8] = [0, 1, 2, 5, 10, 20, 50, 100];

/// Settings that are synchronised across devices if syncSettings is on. Not synchronised are the ones that belong to a device: folders
/// (downloads, synchronisation), parallel downloads (depends on the connection), the device id and the times of the last updates.
pub const SYNCED: [&str; 38] = [
    "lang", "theme", "accent", "accentChosen", "skipBack", "skipFwd", "interval", "onStart", "autoDeleteDl", "discoverOn", "latestRange",
    "confirmUnsub", "notifyNew", "notifyDl", "notifyNext", "stats", "updateCheck", "homeOn", "recExternal", "dirSource", "startView",
    "autoDeleteDays", "historyOn", "histClear", "reviewHide", "trIndex", "audioLevel", "voiceBoost", "sleepFade", "sleepShake", "podroll",
    "queueMax", "queueDl", "autoToc", "autoRewind", "autoSleep", "autoSleepFrom", "autoSleepTo",
];

/// Numbers of episodes of 'Up next' that may be downloaded ahead (qDlN)
const QDL_N: [i64; 5] = [1, 2, 3, 5, 10];
/// Sizes of the subtitles and the read-along view (subSize)
const SUB_SIZES: [&str; 4] = ["s", "m", "l", "xl"];

/// The presets of the equalizer (see 'Sound' in app.js, which holds their curves): off, clearer speech, less bass, more bass, headphones,
/// small speakers, and the own curve of eqBands
pub const EQ_PRESETS: [&str; 7] = ["off", "voice", "lessBass", "moreBass", "headphones", "small", "custom"];

/// Default values of all settings.
///   accent = color scheme: until the user picks one (accentChosen) the default 'petrol' (the colors of the app icon) applies
///   autoDeleteDl = delete a downloaded episode after it has been played to the end; autoDeleteDays = ... this many days after playing
///   dlKeepN = per podcast only the newest N downloads are kept (0 = all); dlMaxGB = storage limit of the downloads (0 = none)
///   dlNoMetered = automatic downloads not over mobile/tethering/metered connections; dlTimeOn/dlFrom/dlTo = automatic downloads only
///     between these times ('HH:MM', may span midnight)
///   discoverOn / homeOn / historyOn = the views 'Discover', 'Recommendations' and 'History' are available; recExternal = the
///     recommendations also suggest podcasts that are not subscribed; podroll = show the podcasts recommended in the feeds of the shows
///     (show page and start page, see podroll.rs); dirSource = podcast directories: 'both', 'apple' or 'pi'; autoToc = a table of
///     contents made from the transcript for episodes without chapters (see toc.rs)
///   queueMax = highest number of episodes in 'Up next' up to which new episodes are put there by themselves (podcasts with 'Put new
///     episodes in Up next', see updater::auto_queue; 0 = no limit); queueDl = also download the episodes put there
///   notifyNew / notifyDl / notifyNext = notifications of new episodes, finished downloads and the next episode of the queue
///   confirmUnsub = ask before unsubscribing; latestRange = period of the 'Latest episodes' view
///   lastRefresh / prevRefresh = times of the last and the previous full update
///   syncDir = folder of the synchronisation across devices ('' = off); deviceId = random id of this device; syncSettings = also
///     synchronise the settings of SYNCED; setTs = time stamps of their last change { key: ms }
///   updateCheck / updateLast = look for a new version of the program, time of the last automatic check
///   wpUrl / wpUser / wpSecret = synchronisation through WordPress ('' = off): address of the plugin's interface, user name and the keys
///     of this device (sealed, see secrets.rs - the password itself is never stored)
///   gpService / gpServer / gpUser / gpPass = gpodder synchronisation ('' = off, 'nextcloud' or 'gpodder'); the password is sealed
///   startView = view shown at program start; histClear = time the history was cleared; reviewHide = year whose review was hidden
///   trIndex = load the transcripts of the subscribed podcasts in the background for the transcript search (see trindex.rs)
///   audioLevel / voiceBoost = even out the loudness of the episodes / make voices clearer (Web Audio in the UI, see 'Sound' in app.js;
///     both off by default)
///   sleepFade = the sleep timer fades the volume out during its last minute and offers to extend it; sleepShake = shaking the phone
///     extends the sleep timer (Android only); both off by default
///   autoRewind = playing on after a pause starts a little earlier - the longer the pause, the further (1 to 15 seconds, see
///     REWIND_STEPS in app.js); on by default (since 3.5.4)
///   podping = new episodes at once through the Podping stream (see podping.rs); on by default, per device (since 3.5.4)
/// - fontScale, a11yFocus, a11yContrast, a11yIcons, a11yMotion, toastLong: accessibility (ui/a11y.js) - font size in percent (100),
///   clear focus ring, higher contrast, states also as symbols, reduced motion, longer messages; all off by default, per device
/// - keys: own keyboard shortcuts of the player (action -> key combination, only the changed ones); per device
/// - updateAuto: download updates in the background and install them when the program quits (see update.rs); on by default, per device
/// - autoBackup: a backup once a week into the folder 'Backups' (see backup.rs); off by default, kept per device (not synchronised)
/// - altPref: which version of the media file is played and downloaded if a feed offers several (<podcast:alternateEnclosure>, see
///   alternates.rs): 'feed' (the file of <enclosure>, default), 'small' (the smallest), 'best' (the highest quality); per device
/// - trModel / trLang / trAuto: transcripts made on this device (see whisper.rs, desktop only): the Whisper model ('' = none downloaded
///   yet, 'tiny', 'base', 'small'), the language of the speech ('auto' = recognised by Whisper, 'show' = the language of the podcast, or a
///   language code), and whether new downloads of episodes without a transcript are transcribed by themselves (off by default); per device
/// - eq / eqBands: the equalizer (since 3.5.1, see EQ_PRESETS; 'off' by default) and the own curve (5 bands at 100 Hz, 300 Hz, 1 kHz,
///   3 kHz and 8 kHz in dB, -12 to +12, used with 'custom'); per device (the right sound depends on the speakers or headphones)
/// - qDlOn / qDlN / qDlWifi (since 3.5.6): download the first qDlN episodes of 'Up next' ahead (off by default; 3; only over connections
///   that are not metered, on by default); per device (see downloads::queue_prefetch)
/// - autoSleep / autoSleepFrom / autoSleepTo / sleepLast (since 3.5.6): start the sleep timer by itself when playback starts between these
///   times ('HH:MM', may span midnight; off by default) with the value last chosen (minutes, 'end' or 'ch1'-'ch3'; 30 until one was chosen)
/// - subSize / subPos (since 3.5.6): size ('s', 'm', 'l', 'xl') and place ('bottom', 'top') of the subtitles of videos and of the
///   read-along view made from the transcript; per device
/// - tray / closeToTray: the icon in the system tray / menu bar (see update_tray in platform.rs, desktop only; on by default) and whether
///   closing the window keeps the program running there (Windows/Linux; off by default); per device
pub fn defaults() -> Map<String, Value> {
    let v = json!({
        "autoDeleteDays": 0, "dlKeepN": 0, "dlMaxGB": 0, "dlNoMetered": false, "dlTimeOn": false, "dlFrom": "22:00", "dlTo": "06:00",
        "startView": "shows", "gpService": "", "gpServer": "", "gpUser": "", "gpPass": "", "wpUrl": "", "wpUser": "", "wpSecret": "",
        "syncDir": "", "deviceId": "", "syncSettings": false, "setTs": {}, "updateCheck": true, "updateAuto": true, "updateLast": 0, "homeOn": true,
        "recExternal": true, "podroll": true, "autoToc": true, "queueMax": 50, "queueDl": false, "dirSource": "both", "notifyNew": true, "notifyDl": true, "notifyNext": true, "dlParallel": 1, "downloadDir": "",
        "stats": true, "skipBack": 15, "skipFwd": 30, "lang": "auto", "theme": "auto", "accent": "petrol", "accentChosen": false,
        "interval": "1d", "onStart": true, "autoDeleteDl": false, "discoverOn": true, "latestRange": "7d", "confirmUnsub": true,
        "lastRefresh": 0, "prevRefresh": 0, "historyOn": true, "histClear": 0, "reviewHide": 0,
        "trIndex": true, "audioLevel": false, "voiceBoost": false, "sleepFade": false, "sleepShake": false, "autoRewind": true, "podping": true,
        "autoBackup": false, "keys": {}, "eq": "off", "eqBands": [0, 0, 0, 0, 0], "tray": true, "closeToTray": false, "altPref": "feed", "trModel": "", "trLang": "auto", "trAuto": false,
        "qDlOn": false, "qDlN": 3, "qDlWifi": true, "autoSleep": false, "autoSleepFrom": "22:00", "autoSleepTo": "06:00", "sleepLast": 30,
        "subSize": "m", "subPos": "bottom",
        "fontScale": 100, "a11yFocus": false, "a11yContrast": false, "a11yIcons": false, "a11yMotion": false, "toastLong": false
    });
    v.as_object().unwrap().clone()
}

/// The current settings and the file they are stored in
pub struct Settings {
    pub v: Map<String, Value>,
    file: PathBuf,
}

/// Is `v` an absolute path (or empty) of reasonable length?
fn dir_ok(v: &str) -> bool {
    v.len() < 1000 && (v.is_empty() || Path::new(v).is_absolute())
}
/// Is `v` a time 'HH:MM'?
fn hhmm(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 5 && b[2] == b':' && v[..2].parse::<u32>().is_ok_and(|h| h < 24) && v[3..].parse::<u32>().is_ok_and(|m| m < 60)
        && b[..2].iter().chain(&b[3..]).all(u8::is_ascii_digit)
}
/// Is `v` an http(s) address (or empty)?
fn web_or_empty(v: &str) -> bool {
    let l = v.to_ascii_lowercase();
    v.is_empty() || l.starts_with("http://") || l.starts_with("https://")
}

impl Settings {
    /// Reads settings.json (if present). If the file is missing or broken, the defaults apply.
    pub fn load(file: PathBuf) -> Settings {
        let mut s = Settings { v: defaults(), file };
        let Ok(text) = std::fs::read_to_string(&s.file) else { return s };
        let Ok(j) = serde_json::from_str::<Value>(&text) else { return s };
        s.apply(&j, Some(&Map::new()));
        let mut ts = Map::new();
        if let Some(o) = j.get("setTs").and_then(Value::as_object) {
            for k in SYNCED {
                if let Some(t) = o.get(k).and_then(Value::as_f64) {
                    ts.insert(k.into(), json!(t as i64));
                }
            }
        }
        s.v.insert("setTs".into(), Value::Object(ts));
        s
    }

    /// Writes settings.json (errors are ignored: the program keeps working with the values in memory, e.g. in a read-only folder)
    pub fn save(&self) {
        if let Ok(text) = serde_json::to_string_pretty(&self.v) {
            let tmp = self.file.with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &self.file);
            }
        }
    }

    pub fn get(&self, k: &str) -> &Value {
        self.v.get(k).unwrap_or(&Value::Null)
    }
    pub fn b(&self, k: &str) -> bool {
        self.get(k).as_bool().unwrap_or(false)
    }
    pub fn i(&self, k: &str) -> i64 {
        self.get(k).as_f64().map(|f| f as i64).unwrap_or(0)
    }
    pub fn s(&self, k: &str) -> String {
        self.get(k).as_str().unwrap_or("").to_string()
    }

    /// The synchronised settings with their time stamps (for the synchronisation), or None if the settings are not synchronised
    pub fn sync_data(&self) -> Option<Value> {
        if !self.b("syncSettings") {
            return None;
        }
        let values: Map<String, Value> = SYNCED.iter().map(|k| (k.to_string(), self.get(k).clone())).collect();
        Some(json!({ "values": values, "ts": self.get("setTs").clone() }))
    }

    /// Applies the settings of `p` - every value is validated individually (type/range), invalid values are ignored. The time of the
    /// change is noted for the synchronised settings that changed (`ts` gives the times instead - values taken over from another device
    /// keep that device's time). Returns the names of the synchronised settings that changed.
    pub fn apply(&mut self, p: &Value, ts: Option<&Map<String, Value>>) -> Vec<&'static str> {
        let before: Vec<Value> = SYNCED.iter().map(|k| self.get(k).clone()).collect();
        let mut set = |k: &str, v: Value| {
            self.v.insert(k.to_string(), v);
        };
        let str_of = |k: &str| p.get(k).and_then(Value::as_str);
        let bool_of = |k: &str| p.get(k).and_then(Value::as_bool);
        // (integers: also floats without fraction, as JSON numbers from the UI may arrive as 15.0)
        let int_of = |k: &str| p.get(k).and_then(|x| x.as_i64().or_else(|| x.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)));
        let num_of = |k: &str| p.get(k).and_then(Value::as_f64).filter(|f| f.is_finite());

        if let Some(v) = str_of("lang").filter(|v| *v == "auto" || LANGS.contains(v)) {
            set("lang", json!(v));
        }
        // Own keyboard shortcuts (ui/app.js, KEY_ACTIONS): action -> combination such as 'Shift+KeyB' ('' = no key); at most 40 entries of
        // letters, digits and '+'
        if let Some(o) = p.get("keys").and_then(Value::as_object) {
            let ok = o.len() <= 40
                && o.iter().all(|(k, v)| {
                    k.len() <= 20 && k.chars().all(|c| c.is_ascii_alphanumeric())
                        && v.as_str().is_some_and(|v| v.len() <= 40 && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '+'))
                });
            if ok {
                set("keys", Value::Object(o.clone()));
            }
        }
        if let Some(v) = str_of("theme").filter(|v| ["auto", "light", "dark"].contains(v)) {
            set("theme", json!(v));
        }
        // Font size in percent (zoom of the window, see platform::apply_theme)
        if let Some(v) = int_of("fontScale").filter(|v| (80..=200).contains(v)) {
            set("fontScale", json!(v));
        }
        if let Some(v) = int_of("dlParallel").filter(|v| (1..=5).contains(v)) {
            set("dlParallel", json!(v));
        }
        // Equalizer (since 3.5.1): the preset and the own curve - 5 bands in whole dB from -12 to +12 (other values are clamped)
        if let Some(v) = str_of("eq").filter(|v| EQ_PRESETS.contains(v)) {
            set("eq", json!(v));
        }
        if let Some(b) = p.get("eqBands").and_then(Value::as_array).filter(|b| b.len() == 5 && b.iter().all(Value::is_number)) {
            let b: Vec<i64> = b.iter().map(|x| x.as_f64().unwrap_or(0.0).round().clamp(-12.0, 12.0) as i64).collect();
            set("eqBands", json!(b));
        }
        if let Some(v) = str_of("altPref").filter(|v| crate::alternates::PREFS.contains(v)) {
            set("altPref", json!(v));
        }
        if let Some(v) = str_of("trModel").filter(|v| v.is_empty() || crate::whisper::MODELS.iter().any(|m| m.0 == *v)) {
            set("trModel", json!(v));
        }
        // (a language code of 2-3 letters, 'auto' or 'show')
        if let Some(v) = str_of("trLang").filter(|v| *v == "auto" || *v == "show" || ((2..=3).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_lowercase()))) {
            set("trLang", json!(v));
        }
        if let Some(v) = str_of("downloadDir").filter(|v| dir_ok(v)) {
            set("downloadDir", json!(v));
        }
        for k in ["stats", "accentChosen", "onStart", "autoDeleteDl", "discoverOn", "confirmUnsub", "notifyNew", "notifyDl", "notifyNext",
            "syncSettings", "updateCheck", "updateAuto", "a11yFocus", "a11yContrast", "a11yIcons", "a11yMotion", "toastLong", "homeOn", "historyOn", "dlNoMetered", "dlTimeOn", "recExternal", "podroll", "trIndex", "audioLevel", "voiceBoost",
            "autoToc", "autoRewind", "podping", "sleepFade", "queueDl", "sleepShake", "autoBackup", "trAuto", "tray", "closeToTray",
            "qDlOn", "qDlWifi", "autoSleep"]
        {
            if let Some(v) = bool_of(k) {
                set(k, json!(v));
            }
        }
        for k in ["skipBack", "skipFwd"] {
            if let Some(v) = int_of(k).filter(|v| SKIPS.contains(v)) {
                set(k, json!(v));
            }
        }
        if let Some(v) = str_of("accent").filter(|v| ACCENTS.contains(v)) {
            set("accent", json!(v));
        }
        if let Some(v) = str_of("interval").filter(|v| interval_ms(v).is_some()) {
            set("interval", json!(v));
        }
        if let Some(v) = str_of("latestRange").filter(|v| latest_range_ms(v).is_some()) {
            set("latestRange", json!(v));
        }
        for k in ["lastRefresh", "prevRefresh", "updateLast"] {
            if let Some(v) = num_of(k) {
                set(k, json!(v as i64));
            }
        }
        if let Some(v) = str_of("syncDir").filter(|v| dir_ok(v)) {
            set("syncDir", json!(v));
        }
        if let Some(v) = str_of("deviceId").filter(|v| v.len() == 32 && v.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())) {
            set("deviceId", json!(v));
        }
        if let Some(v) = num_of("histClear").filter(|v| *v >= 0.0) {
            set("histClear", json!(v as i64));
        }
        if let Some(v) = int_of("reviewHide").filter(|v| (0..10000).contains(v)) {
            set("reviewHide", json!(v));
        }
        if let Some(v) = str_of("startView").filter(|v| START_VIEWS.contains(v)) {
            set("startView", json!(v));
        }
        if let Some(v) = int_of("autoDeleteDays").filter(|v| DL_DAYS.contains(v)) {
            set("autoDeleteDays", json!(v));
        }
        if let Some(v) = int_of("queueMax").filter(|v| QUEUE_MAX.contains(v)) {
            set("queueMax", json!(v));
        }
        if let Some(v) = int_of("qDlN").filter(|v| QDL_N.contains(v)) {
            set("qDlN", json!(v));
        }
        if let Some(v) = str_of("subSize").filter(|v| SUB_SIZES.contains(v)) {
            set("subSize", json!(v));
        }
        if let Some(v) = str_of("subPos").filter(|v| *v == "bottom" || *v == "top") {
            set("subPos", json!(v));
        }
        // (the last sleep timer: minutes 1-600, or 'end' / 'ch1'-'ch3')
        if let Some(v) = int_of("sleepLast").filter(|v| (1..=600).contains(v)) {
            set("sleepLast", json!(v));
        } else if let Some(v) = str_of("sleepLast").filter(|v| ["end", "ch1", "ch2", "ch3"].contains(v)) {
            set("sleepLast", json!(v));
        }
        if let Some(v) = int_of("dlKeepN").filter(|v| DL_KEEP.contains(v)) {
            set("dlKeepN", json!(v));
        }
        if let Some(v) = int_of("dlMaxGB").filter(|v| DL_GB.contains(v)) {
            set("dlMaxGB", json!(v));
        }
        for k in ["dlFrom", "dlTo", "autoSleepFrom", "autoSleepTo"] {
            if let Some(v) = str_of(k).filter(|v| hhmm(v)) {
                set(k, json!(v));
            }
        }
        if let Some(v) = str_of("dirSource").filter(|v| ["both", "apple", "pi"].contains(v)) {
            set("dirSource", json!(v));
        }
        if let Some(v) = str_of("gpService").filter(|v| ["", "nextcloud", "gpodder"].contains(v)) {
            set("gpService", json!(v));
        }
        if let Some(v) = str_of("gpServer").filter(|v| v.len() < 500 && web_or_empty(v.trim())) {
            set("gpServer", json!(v.trim()));
        }
        if let Some(v) = str_of("gpUser").filter(|v| v.len() < 200) {
            set("gpUser", json!(v.trim()));
        }
        if let Some(v) = str_of("gpPass").filter(|v| v.len() < 4000) {
            set("gpPass", json!(v));
        }
        if let Some(v) = str_of("wpUrl").filter(|v| v.len() < 1000 && web_or_empty(v)) {
            set("wpUrl", json!(v));
        }
        if let Some(v) = str_of("wpUser").filter(|v| v.len() < 200) {
            set("wpUser", json!(v));
        }
        if let Some(v) = str_of("wpSecret").filter(|v| v.len() < 8000) {
            set("wpSecret", json!(v));
        }
        // Time stamps of the synchronised settings that changed
        let now = chrono::Utc::now().timestamp_millis();
        let mut changed = Vec::new();
        let mut set_ts = self.get("setTs").as_object().cloned().unwrap_or_default();
        for (idx, k) in SYNCED.iter().enumerate() {
            if *self.get(k) != before[idx] {
                let t = ts.and_then(|m| m.get(*k)).and_then(Value::as_f64).map(|f| f as i64).unwrap_or(now);
                set_ts.insert(k.to_string(), json!(t));
                changed.push(*k);
            }
        }
        self.v.insert("setTs".into(), Value::Object(set_ts));
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Accessibility: everything off by default, the font size only within 80-200 %
    #[test]
    fn accessibility() {
        let mut s = Settings { v: defaults(), file: PathBuf::from("/nonexistent/settings.json") };
        assert_eq!(s.i("fontScale"), 100);
        assert!(["a11yFocus", "a11yContrast", "a11yIcons", "a11yMotion", "toastLong"].iter().all(|k| !s.b(k)));
        s.apply(&json!({ "fontScale": 125, "a11yContrast": true }), None);
        assert_eq!(s.i("fontScale"), 125);
        assert!(s.b("a11yContrast"));
        s.apply(&json!({ "fontScale": 500 }), None);
        assert_eq!(s.i("fontScale"), 125, "out of range ignored");
    }

    /// Own keyboard shortcuts: only plain combinations are taken over
    #[test]
    fn keys() {
        let mut s = Settings { v: defaults(), file: PathBuf::from("/nonexistent/settings.json") };
        s.apply(&json!({ "keys": { "play": "KeyK", "share": "Shift+KeyS", "mute": "" } }), None);
        assert_eq!(s.get("keys")["share"], "Shift+KeyS");
        s.apply(&json!({ "keys": { "play": "<script>" } }), None);
        assert_eq!(s.get("keys")["play"], "KeyK", "invalid value ignored");
        s.apply(&json!({ "keys": {} }), None);
        assert!(s.get("keys").as_object().unwrap().is_empty());
    }

    #[test]
    fn validation() {
        let mut s = Settings { v: defaults(), file: PathBuf::from("/nonexistent/settings.json") };
        let ch = s.apply(&json!({ "lang": "xx", "theme": "dark", "skipBack": 7, "skipFwd": 45, "dlFrom": "24:00", "dlTo": "05:30",
            "downloadDir": "relative/path", "deviceId": "0123456789abcdef0123456789abcdef" }), None);
        assert_eq!(s.s("lang"), "auto");
        assert_eq!(s.s("theme"), "dark");
        assert_eq!(s.i("skipBack"), 15);
        assert_eq!(s.i("skipFwd"), 45);
        assert_eq!(s.s("dlFrom"), "22:00");
        assert_eq!(s.s("dlTo"), "05:30");
        assert_eq!(s.s("downloadDir"), "");
        assert_eq!(s.s("deviceId").len(), 32);
        assert_eq!(ch, vec!["theme", "skipFwd"]);
        assert!(s.get("setTs")["theme"].as_i64().unwrap() > 0);
    }
}
