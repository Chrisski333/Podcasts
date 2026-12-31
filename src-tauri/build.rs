// Build script.
// 1. Lets tauri-build generate the code for the configuration (tauri.conf.json), the capabilities and the icons.
// 2. Builds the access key of the Podcast Index into the program: from the file pikey.json ({"key": "...", "secret": "..."}) next to
//    this script, or from the variables PODCASTINDEX_API_KEY / PODCASTINDEX_API_SECRET of the build. The release workflow writes the
//    file from the secrets of the repository; it is never part of the repository (.gitignore). Without a key the Podcast Index stays off
//    and the program uses the Apple directory only.
// (3. and 4. below: the key of the update signatures, the CarPlay part of the iOS version)
fn main() {
    println!("cargo:rerun-if-changed=pikey.json");
    println!("cargo:rerun-if-env-changed=PODCASTINDEX_API_KEY");
    println!("cargo:rerun-if-env-changed=PODCASTINDEX_API_SECRET");
    // 3. The public key of the update signatures (see src/update.rs; set by the release workflow from the repository variable
    //    TAURI_UPDATER_PUBKEY), read with option_env! - only the rebuild has to be triggered here
    println!("cargo:rerun-if-env-changed=PODCASTS_UPDATER_PUBKEY");
    let from_file = std::fs::read_to_string("pikey.json").ok().filter(|s| s.contains("\"key\""));
    let key = from_file.or_else(|| {
        let k = std::env::var("PODCASTINDEX_API_KEY").ok().filter(|v| !v.is_empty())?;
        let s = std::env::var("PODCASTINDEX_API_SECRET").ok().filter(|v| !v.is_empty())?;
        // (the values are plain letters and digits; quotes would break the JSON, so they are dropped)
        Some(format!("{{\"key\":\"{}\",\"secret\":\"{}\"}}", k.replace('"', ""), s.replace('"', "")))
    });
    if let Some(k) = key {
        // (one line: cargo reads the value up to the end of the line)
        println!("cargo:rustc-env=PODCASTS_PIKEY={}", k.replace(['\n', '\r'], ""));
    }
    // 4. iOS (since 3.5.4): the Swift package with the CarPlay part (src-tauri/ios/CarPlay, see src/carplay.rs) is built and linked into
    //    the app. Only possible on a Mac (the iOS build runs on one, see .github/workflows/ios.yml).
    println!("cargo:rerun-if-changed=ios/CarPlay");
    #[cfg(target_os = "macos")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        tauri_utils::build::link_apple_library("PodcastsCarPlay", "ios/CarPlay");
    }
    tauri_build::build()
}
