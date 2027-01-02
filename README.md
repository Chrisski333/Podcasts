# AUTEVICO Mediaverse Podcasts

Subscribe to, download and listen to podcasts - audio **and** video. Part of **AUTEVICO Mediaverse**, a family of media programs; the
short name of the program is **Podcasts**. Runs on Windows, macOS and Linux, built with [Tauri](https://tauri.app/): the program core is
written in Rust, the user interface is plain HTML, CSS and JavaScript in the WebView of the system. The interface is available in 15
languages (German, English, Czech, Welsh, Danish, French, Irish, Italian, Dutch, Norwegian, Polish, Portuguese, Slovak, Swedish, Spanish).
All translations - program texts, help and WordPress plugin - are listed side by side in [docs/translations.xlsx](docs/translations.xlsx).

Licensed under the [GNU General Public License, version 3](LICENSE).

## Download

The installable packages of every version are on the [releases page](https://github.com/Chrisski333/Podcasts/releases):
Windows (installer `.exe` and `.msi`), macOS (`.dmg`, one universal app for Apple silicon and Intel) and Linux (`.AppImage`, `.deb`,
`.rpm`). The WordPress plugin for the synchronisation is attached to every release as `mediaverse-podcasts-sync.zip`.

Windows setup (`.exe`, since 3.3.1; template `src-tauri/windows/installer.nsi`): it starts with a choice of language - preselected is the
language of Windows, or English if the program has no translation for it - and installs **for all users** of the computer by default
(Program Files); "Only for me" installs into the own profile without administrator rights. If the account is no administrator, Windows
asks for the password of an administrator (UAC) when "for all users" is chosen. A shortcut on the desktop is only created if it is
ticked on the last page (off by default). Silent installs: `/S` (all users, needs an elevated prompt), `/S /CurrentUser` (only for
me).

Windows Installer package (`.msi`, since 3.3.2; template `src-tauri/windows/main.wxs`), meant above all for distribution by
administrators: it is shown in the language of Windows (13 languages; Irish, Welsh and languages the program has no translation for get
English) - a choice of the language at the start is not possible in this format. The page "Installation type" offers "For all users"
(preselected; Windows asks for administrator rights, for a standard account the password of an administrator) and "Only for me"
(`%LOCALAPPDATA%\Programs`, no rights needed), plus "Create desktop shortcut" (not ticked). Without pages: `msiexec /i <file>.msi /qn`
installs for all users, `MSIINSTALLPERUSER=1` only for the user, `INSTALLDESKTOPSHORTCUT=1` adds the desktop shortcut,
`TRANSFORMS=:1031` forces a language (language id). The bundler builds one `.msi` per language; `src-tauri/windows/merge-msi.ps1` puts
them into one package with embedded language transforms (texts in `src-tauri/windows/msi/<culture>.wxl`).

Why two setups: the `.exe` is the setup for users (language choice, its own pages); Windows Installer packages are what companies and
schools use to install programs on many computers (group policy, Intune, software distribution). Both install the same program.

Android (test version): the pre-release [android-test](https://github.com/Chrisski333/Podcasts/releases/tag/android-test) holds an
`.apk` for phones with 64-bit ARM (nearly all current ones). Open it on the phone; Android asks once to allow installing apps from that
source. It is a test version: the layout is adapted to phones (the sidebar opens with the button at the top left, the back button goes
back through the views), but choosing a download folder and the folder synchronisation are not available there. Playback goes on with
the screen off; a notification, the lock screen, headset buttons, a home screen widget and Android Auto control it (see "Android" below).

iPhone and iPad (test version, since 3.1.1): the pre-release [ios-test](https://github.com/Chrisski333/Podcasts/releases/tag/ios-test)
holds `Mediaverse-Podcasts-<version>-ios.ipa`. The app is not in the App Store: without signing secrets (see "Builds on GitHub") the `.ipa` is unsigned and has
to be signed with your own Apple account while installing, e.g. with Sideloadly or AltStore on a computer (a free Apple account works;
such an installation runs for 7 days and is then signed again). Playback goes on in the background and with the screen locked; backups
and exported files are in the Files app under "On My iPhone" > "Podcasts". Like on Android, a download folder and the folder
synchronisation cannot be chosen; the Chromecast search may find no devices (iOS limits the search in the local network for apps that
are not from the App Store) - AirPlay is built in. CarPlay (since 3.5.4) needs a build with Apple's CarPlay entitlement (see "Builds on
GitHub").

## Build it yourself

Requirements:

- [Rust](https://rustup.rs/) (stable) and [Node.js](https://nodejs.org/) (LTS, includes npm)
- Linux: the WebView and its build tools, e.g. on Debian/Ubuntu
  `sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`
- macOS: the Xcode command line tools (`xcode-select --install`); Windows: the Microsoft C++ Build Tools and WebView2 (part of Windows 10/11)
- [CMake](https://cmake.org/) on all desktop systems (it builds whisper.cpp, the speech recognition of the transcripts made on the device;
  its build settings are in `src-tauri/.cargo/config.toml`)

```
git clone https://github.com/Chrisski333/Podcasts.git
cd Podcasts
npm install
npm run dev        # starts the program in development mode (the interface reloads on changes)
npm run build      # builds the installable packages of the current system (src-tauri/target/release/bundle/)
npm run icons      # regenerates every icon file from ui/icon.svg
npm run translations  # rewrites docs/translations.xlsx (needs Python with openpyxl)
```

`node_modules/` and `src-tauri/target/` are not in the repository (see `.gitignore`); `npm install` and the build recreate them.

The Podcast Index directory needs an access key. It is built into the program from `src-tauri/pikey.json`
(`{"key": "...", "secret": "..."}`, not in the repository) or from the environment variables `PODCASTINDEX_API_KEY` /
`PODCASTINDEX_API_SECRET` of the build. Without a key the program uses the Apple directory only.

### Builds on GitHub

The workflow `.github/workflows/build.yml` builds macOS (universal), Windows and Linux and publishes the packages as a GitHub release
named after the version (e.g. `v3.0.0`; building a version again replaces its files). It runs from the Actions tab ("Build" -> "Run
workflow"), for a pushed tag such as `v3.0.0`, or for a push with `[build]` in the commit message. The Podcast Index key comes from the
repository secrets `PODCASTINDEX_API_KEY` / `PODCASTINDEX_API_SECRET`. The newest release is kept; older ones are deleted 7 days after a
newer one appeared, at most 10 are kept.

Signing: without signing certificates the packages are unsigned (macOS: right-click -> Open on the first start; Windows: SmartScreen
asks once). With an Apple developer account, the repository secrets `APPLE_CERTIFICATE` (the Developer ID Application certificate as
base64 .p12), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD` (app-specific password) and
`APPLE_TEAM_ID` make the workflow sign and notarise the macOS app.

Automatic updates (macOS, Windows, Linux): the program installs new versions itself only if the release packages are signed with an
update key. Set it up once:

1. Create the key pair on your computer: `npx tauri signer generate -w ~/.tauri/podcasts.key` (in the project folder; choose a password).
   Keep the private key file and its password safe - without them no further update can be published for installed copies.
2. In the repository settings ("Secrets and variables" -> "Actions"), add the **secrets** `TAURI_SIGNING_PRIVATE_KEY` (the content of
   `~/.tauri/podcasts.key`) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (its password), and on the "Variables" tab the **variable**
   `TAURI_UPDATER_PUBKEY` (the content of `~/.tauri/podcasts.key.pub`; the public key is not secret).
3. Build a release (`[build]`). The workflow then also uploads the signatures (`*.sig`), the macOS update package (`.app.tar.gz`) and
   `latest.json`, which the program reads from `releases/latest/download/latest.json`.

Only copies built with the public key can update themselves; older copies show the notice and are updated once by hand. Without the
key the program keeps showing the notice with a link to the release page.

Android: the workflow `.github/workflows/android.yml` generates the Android project (`tauri android init`, not part of the
repository), allows plain HTTP for the local media server, builds the APK for 64-bit ARM, signs it and replaces the APK of the
pre-release `android-test`. It runs from the Actions tab ("Android" -> "Run workflow") or for a push with `[android]` or `[build]` in
the commit message. Without the repository secrets `ANDROID_KEYSTORE` (keystore as base64), `ANDROID_KEYSTORE_PASSWORD` and
`ANDROID_KEY_ALIAS` every build gets a new test key, so an installed test version has to be uninstalled before installing a newer one.

iOS/iPadOS: the workflow `.github/workflows/ios.yml` runs on macOS, generates the Xcode project (`tauri ios init`, not part of the
repository; `src-tauri/Info.ios.plist` adds background audio, the Documents folder in the Files app, plain HTTP and the local network),
builds the app for devices (`.ipa`) and replaces the files of the pre-release `ios-test`. It runs from the Actions
tab ("iOS" -> "Run workflow") or for a push with `[ios]` or `[build]` in the commit message. With the repository secrets
`IOS_CERTIFICATE` (signing certificate, .p12 as base64), `IOS_CERTIFICATE_PASSWORD`, `IOS_MOBILE_PROVISION` (provisioning profile as
base64) and `APPLE_DEVELOPMENT_TEAM` of a paid Apple Developer account the `.ipa` is signed for the devices of the profile (ad hoc);
without them it is unsigned. CarPlay (since 3.5.4): the Swift package `src-tauri/ios/CarPlay` is always built in (`build.rs`), but
CarPlay shows the app only if Apple has granted the CarPlay audio entitlement to the developer account
(https://developer.apple.com/carplay/) - then set the repository variable `IOS_CARPLAY` to `true`: the workflow adds the CarPlay scene to
the Info.plist and the entitlement `com.apple.developer.carplay-audio` (the provisioning profile must contain it).

### Tests

```
cd src-tauri && cargo test     # unit tests of the program core (feeds, OPML, sync, encryption, chapters, transcripts, ...)
npm run e2e                     # end-to-end test of the real program (Linux: needs tauri-driver, WebKitWebDriver and a display)
```

The end-to-end test (`tests/e2e/e2e.mjs`) starts the debug build through `tauri-driver` (`cargo install tauri-driver`; on
Debian/Ubuntu `WebKitWebDriver` comes with the package `webkit2gtk-driver`) against a local test server: subscribing, covers, download,
playback through the local media server, queue, playlists, smart playlists, ratings and favorites, adding new episodes to Up Next by
themselves, groups, notes, versions of an episode, soundbites, the mini player, the tray setting, importing a podcast list, the equalizer, place and license, comments (from a local Mastodon-style server), own clips, the import from AntennaPod, 'ends at' and the listening time planner, local audio
files and audio books, the table of contents from a transcript, rewinding after a pause, the Markdown export of notes, quotes (text and
picture), Podping (from a local WebSocket server), the new keyboard shortcut actions, the sleep timer by chapters, own chapters (set,
rename, delete, export, synchronised), the release rhythm of a weekly test feed, reminders 'Listen later' (set, due, removed), the
picture in picture button, the declared schedule of a feed (<podcast:updateFrequency>, also 'finished'), covers in several sizes,
subtitles and the read-along view, Up Next downloaded ahead and the automatic sleep timer (both off by default), transcripts made on the device (with E2E_WHISPER_MODEL = path of
ggml-tiny.bin), the synchronisation of two devices through a folder and accessibility
(axe-core checks every view, the settings, a menu and a window; real key presses for lists, menus and windows). On a server without
a display run it with `xvfb-run npm run e2e`. Build the program first (`cd src-tauri && cargo build`): the interface is built into the
program, so a change in `ui/` needs a new build.

## Features

- **Search**: the search field in the sidebar only searches - what it searches depends on the current view: Discover = the whole Apple podcast
  directory, Shows = the subscribed shows, Latest episodes / Up next / Saved / Downloads / Recommendations = the episodes of that view, show page = the
  episodes of that show. The placeholder names the searched area. The filters of the view still apply. The button in the search field chooses the searched fields: podcast names,
  episode titles, podcast descriptions and transcripts (all four by default, at least one stays selected; transcripts only find
  episodes already in the transcript search index)
- **Add feed**: "Add feed…" in the sidebar (above "Import OPML…") subscribes to a podcast by its feed URL - also when Discover is switched off
- **Discover**: top charts (per country and category, up to 200) and search in the Apple directory and/or Podcast Index (settings, tab
  "Podcasts", default both: the lists are merged alternately, the same podcast appears once; Podcast Index adds its trending podcasts of
  the country's language and searches podcast names and publishers). The charts also offer "All countries": Apple has no charts across
  countries, so the charts of several large countries are merged (with a language filter: the countries of that language), Podcast Index
  gives its worldwide trends (optionally of one language). The Podcast Index key is written into the build from the repository
  secrets `PODCASTINDEX_API_KEY` / `PODCASTINDEX_API_SECRET` (`src-tauri/pikey.json`, read by `src-tauri/build.rs`, not in the repository; for development the environment variables of
  the same names). For a search the country can be
  "All countries" (default): Apple has no list across all countries, so the search asks several large storefronts and merges the results.
  Results can be filtered (category, hide subscribed) and sorted; subscribed podcasts are marked with a check mark. Right click on a podcast: subscribe / unsubscribe,
  information, or "do not suggest again" (the list of hidden podcasts can be reset in the settings). The whole view can be switched off in the settings
- **Malformed feeds**: simple XML defects are corrected automatically so that such podcasts can still be subscribed - unescaped HTML or `<`
  in titles/descriptions (would otherwise hide episodes), stray `<?` (e.g. `<?php`), an XML declaration without `?>`, junk before or after the
  document, unclosed CDATA sections, attributes with missing or unbalanced quotes, stray `<`/`<!`, stray or missing closing tags (the tags
  are balanced), cut-off feeds (closed after the last complete episode); if the parser silently loses episodes the repaired version is used.
  The same repair applies to subscribing, updating, previews and the OPML import (whose list of failed podcasts names the reason).
  Named HTML entities such as `&uuml;` are decoded, and the character encoding is detected (BOM, UTF-16, Content-Type header,
  XML declaration; Latin-1 / Windows-1252 feeds are no longer read as UTF-8) (see the tolerant XML reader in `src-tauri/src/feedparse.rs`)
- **Unreachable feeds**: every update is recorded. If the last update failed, a warning sign (color of the scheme) appears at the top left of the
  tile; its tooltip names the last successful update. The info window shows the last successful update and the failed attempts since then.
  A podcast counts as permanently unreachable after at least 3 failures in a row over 3 days with "gone" errors (HTTP 404/410, unknown domain,
  no podcast feed) or over 30 days with any errors; it is then skipped at startup, tried at most once a day, and its info window offers
  "Try again" and "Search the directory for a new address". Feeds that moved for good (redirect 301/308 or `<itunes:new-feed-url>`) are
  followed and their new address is stored
- **Notifications** (system notifications, each kind can be switched off in the settings, tab "Notifications"): new episodes after an update
  (collected into one notification; a podcast can be excluded in its info window; only episodes of the last 7 days), finished downloads
  and the start of the next episode from "Up next" (both only while the program is in the background). Bringing the window to the front shortly after a notification (usually by clicking it) opens the matching place
- **Unsubscribe**: also from the info window (bottom left); the app asks first (with "Don't ask again"; can be switched in the settings)
- **Now Playing** (top of the sidebar): the episode that is playing - cover, date and length, title, podcast, play/pause, add to a
  playlist, people, description, chapters and transcript (it follows the playback inside its own box) - and below it **Up Next**:
  the episodes played afterwards, either the playlist that was started (named, with a link) or an own selection (episode menu: "Add to
  Up Next"); entries can be moved (drag and drop, or up, down, to the top through their menu) or removed, an own selection can be saved as a playlist, and the
  list can be cleared. The search field searches Up Next. (Up Next replaces the former view of the same name; the player button opens
  Now Playing.)
- **Playlists**: own view with all playlists (picture: the cover of the podcast, or with several podcasts their covers side by side like
  a folder on Android - up to 16, with more than 16 the first 15 and "…"; number of episodes, length; right click: play, rename,
  delete) and one view per playlist (play, rename, delete with confirmation, episodes moved by drag and drop or up/down/to the top and removed
  through their menu). Episodes are added through their menu or the details ("Add to playlist…": an existing playlist or a new one with the episode).
  Playing a playlist puts its other episodes at the top of Up Next (what was there follows); starting an episode in the view of a playlist
  puts the episodes after it at the top of Up Next. Tables `playlists` (`uid` across devices) / `playlist_items`; synchronised across
  devices (newest version of a playlist wins, deletions in `playlist_gone`).
- **Smart playlists** (since 3.3.3; `src-tauri/src/smartlist.rs`, column `playlists.rules`): "Smart playlist" in the view "Playlists"
  creates a list that fills itself by rules instead of chosen episodes: status (unplayed, played, started, not started), podcast,
  category, language, downloaded, saved, length at least / at most (minutes), published in the last N days, title contains a text -
  "all rules" or "at least one rule", a sort order (newest, oldest, shortest, longest, by podcast) and an optional maximum number.
  Only episodes of subscribed podcasts are taken. Only the rules are stored; they are turned into SQL (fixed pieces, values as
  parameters) every time the list is shown, counted or played, so it is always up to date. The editor shows how many episodes match
  while editing; "Edit rules" on the list's page changes them. Episodes cannot be added, moved or removed by hand; playing, renaming,
  deleting, backups and the synchronisation (the rules travel with the playlist; podcasts are named by their feed address) work as for
  other playlists. Versions before 3.3.3 show a synchronised smart playlist as an empty playlist. Since 3.4.0 there is also the rule
  "rating at least N stars".
- **Ratings and favorites** (since 3.4.0; columns `episodes.rating` 0-5 and `rating_ts`): every episode can get 1 to 5 stars - in the
  context menu of an episode ("Rate"), in the episode window and in "Now Playing" (five stars as a radio group: a click chooses, a click
  on the chosen star removes the rating, the arrow keys move and choose) and with own keyboard shortcuts for the playing episode
  (actions "Rate episode: 1 of 5" ... "5 of 5" and "Remove the episode's rating", without keys by default). Rated episodes show small
  stars in the lists (screen readers get "Rating: 4 of 5 stars" in the summary of the row). The view "Favorites" lists the rated
  episodes, best first (among the same rating the most recently rated first), with filters by podcast and minimum rating (remembered).
  Ratings are synchronised like the other episode states (the newer change wins; older versions ignore them) and are part of backups.
- **Groups of podcasts** (since 3.4.1; `src-tauri/src/groups.rs`, columns `shows.groups` - JSON array of names - and `groups_ts`):
  own groups such as "News" or "Kids"; a podcast can be in several. Assigned in the context menu of a podcast ("Groups…", with a field
  for new groups) or in its information window (names separated by commas). The view "Shows" gets a row with "All" and one button per
  group (with its number of podcasts) above the filter bar; the button at its end opens "Manage groups" (rename - merges with a group of
  the same name - and delete; the podcasts stay subscribed). A group exists while a podcast is in it. Smart playlists offer the rule
  "Group". The groups of a podcast are synchronised (the newer list wins). OPML export writes them as `category="/News,/Kids"`; the
  import takes groups from that attribute (last part of each path) and from folder outlines around the podcasts (the innermost folder).
- **Notes on episodes** (since 3.4.1; columns `episodes.note`, up to 5000 characters, and `note_ts`): a note field in the episode window
  and in "Now Playing" (saved by itself while typing, an empty field removes the note) and "Add note…" / "Edit note…" in the context
  menu of an episode. Episodes with a note show a small note sign in the lists (screen readers: "Has a note"). The search has a fifth
  field "Notes" that finds the notes of episodes and of bookmarks; smart playlists offer the rule "Has a note". Notes are synchronised
  (the newer change wins) and part of backups. Bookmarks keep their own notes for single places in an episode.
- **Tray icon** (since 3.5.0, desktop only; `update_tray` in `src-tauri/src/platform.rs`, settings `tray` - on by default - and
  `closeToTray` - off by default, Windows/Linux -, both per device): an icon in the notification area of the taskbar (Windows), the
  indicator area (Linux, needs `libayatana-appindicator3`) or the menu bar (macOS). Its menu shows the episode playing (the UI reports
  its title with `app:playing`) and offers play/pause, skip back/forward, the mini player, show the window and quit; a left click on
  the icon brings the window to the front (Windows). With `closeToTray`, closing the window only hides it and the playback goes on. The
  texts come from the UI like those of the macOS menu (`menu:labels`); the menu is rebuilt only when its contents changed.
- **Mini player** (since 3.5.0, desktop only; `set_mini` in `platform.rs`, command `app:mini`): the main window becomes a small player
  (420 × 150, in front of other windows, in the bottom right corner of its screen) that shows only the player bar in two rows (class
  `mini` on `<html>`, see `styles.css`); the size, position and a maximised state of before come back when it is switched off. It is the
  same window, so the playback is not interrupted. Button on the right of the player bar, Ctrl+Shift+M (macOS: ⌘⇧M, also in the menu
  "Window") and the tray menu.
- **Soundbites** (since 3.5.0; column `episodes.soundbites`, JSON `[{ start, dur, title }]`): the parts of an episode a podcast picked
  (Podcasting 2.0 `<podcast:soundbite startTime=".." duration="..">title</podcast:soundbite>`; 1 second to 5 minutes, at most 20) are
  listed in the episode window and in "Now Playing". A click plays just that part and pauses at its end (`state.clip` in `app.js`; moving
  out of the part or loading another episode ends this); the share button makes a link with its time.
- **Sharing playlists** (since 3.5.0; `src-tauri/src/playlistshare.rs`): "Share…" in a playlist's menu and on its page saves it as a
  *podcast list* - the open Podcasting 2.0 format for lists of episodes, an RSS channel with `<podcast:medium>podcastL</podcast:medium>`
  and `<podcast:remoteItem feedGuid=".." feedUrl=".." itemGuid=".."/>` per episode, which other podcast apps read too - or as an M3U8
  playlist with the addresses of the files for media players. A smart playlist is saved with the episodes it finds at that moment.
  "Import playlist…" in "Playlists" makes a new playlist of a podcast list: podcasts not known yet are loaded without subscribing them
  (at most 50 per list; the clean-up keeps them while their episodes are in a playlist), the episodes are found by their guid, and
  missing ones are reported.
- **Own clips** (since 3.5.2; `src-tauri/src/clips.rs`, command `clips:export`): "Create clip…" in an episode's menu and in "Now
  Playing" opens a window to mark a part (start and end as times or the current position, at most 10 minutes), listen to it and save it
  as an audio file. MP3 episodes are cut without new encoding: the MPEG frames of the part are copied (a leading Xing/Info frame is left
  out) behind a small ID3v2 tag with title and podcast; a file on the server is only loaded up to the end of the part. Other formats
  are decoded with Symphonia and saved as 16-bit WAV (desktop only).
- **Import from other apps** (since 3.5.2; `src-tauri/src/appimport.rs`): "Import from another app…" in the sidebar reads the database
  export of AntennaPod (Settings → Import/Export → Database export), of Pocket Casts (Android: "Export database", also zipped) or the
  library of Apple Podcasts on the Mac (`MTLibrary.sqlite`, which macOS can read directly). The app is recognised by its tables;
  missing columns are read as empty. Subscriptions with a feed address can be subscribed (Pocket Casts keeps none: its OPML export is
  imported first, its episodes are found by audio address or title); episodes are matched by guid, audio address or title, and their
  played state, position, last playback and favourite (as "Saved") are taken over where they are further along than here.
- **Ends at and listening time planner** (since 3.5.2; `src-tauri/src/planner.rs`, commands `queue:remaining` and `queue:plan`): the head
  of "Up Next" shows the time left and when the queue (and the rest of the episode playing) ends at the current speed. "Plan listening
  time…" fills a time span with unplayed episodes of the subscriptions (optionally of one group; started ones first, then newest, oldest
  or shortest first; no trailers) that fit at that speed, to add to or replace "Up Next".
- **Local audio files and audio books** (since 3.5.3, desktop; `src-tauri/src/local.rs`, command `local:addFolder`): "Add local audio
  files…" in the sidebar makes a folder a podcast (feed address `local:<folder>`). A folder with audio files of its own is one podcast;
  otherwise each sub folder with audio files is one (an audio book each), and sub folders named like "CD 1", "Disc 2", "Teil 3" stay
  together. MP3, M4A/M4B, AAC, Ogg/Opus, FLAC and WAV are read (up to 3000 files, 6 levels deep) in natural order ("2" before "10");
  title, album, artist, length and cover come from the tags (Symphonia; MP4 length from `mvhd`) or a picture in the folder
  (cover/folder/front.jpg). The files count as downloaded - played from their place, never deleted; they play one after the other,
  chapters of MP3 (ID3 CHAP) and MP4/M4B files (QuickTime chapter track or Nero `chpl`) are shown. "Read folder again" (the refresh of the podcast) takes in new, changed and
  removed files. Local podcasts are not synchronised, not exported to OPML, not in "Latest Episodes", not downloaded or deleted by rules.
- **Table of contents from transcripts** (since 3.5.3; `src-tauri/src/toc.rs`, setting `autoToc`, on by default): an episode without
  chapters but with a timed transcript (from the feed or made on the device) gets sections, served as its chapters and marked `gen`
  (the side panel says "Made automatically from the transcript"). TextTiling: blocks of 30 s, words in nearly half of all blocks or
  more left out (so no stop word lists - every language), cosine of the 2 minutes before and after every gap, the deepest valleys of
  the similarity become borders (at most one per 4 minutes, at least 2.5 minutes apart); the title of a section is its up to three
  most characteristic words. Episodes under 8 minutes or 600 words get none.
- **Sharing quotes** (since 3.5.4): select text in the transcript (the button "Share quote" appears in its bar; or right-click a
  section) - a window shows the quote as text (in the quotation marks of the language, with episode, podcast, time and a link to the
  episode at that place) and as a square picture (1080 × 1080: accent colour gradient, the quote, cover, title, podcast, speaker and time;
  drawn on a canvas in `ui/app.js`). Copy the text, save the picture (PNG; `notesexport::save_quote_image`, iOS: Files app, folder
  "Quotes") or the share sheet of the system. At most 500 characters. The keyboard shortcut "Share the current place as a quote" takes
  the section of the transcript being played.
- **Exporting notes** (since 3.5.4; `src-tauri/src/notesexport.rs`): "Export notes…" in the view "Bookmarks" (everything), in the menu
  of a podcast and of an episode, and in the "Bookmarks" tab of the side panel saves a Markdown file (Obsidian, Notion, Logseq, ...): per
  episode a heading, podcast, date, rating and the web page of the podcast, the note, and the bookmarks with time, note and a link that plays the episode from
  there (`#t=` media fragment; not for local files). If a transcript is on the device (cache or made on the device - nothing is loaded
  for the export), the words spoken at a bookmark follow as a quote. Ordered by podcast, then date; iOS: Files app, folder "Notes".
- **Rewind after a pause** (since 3.5.4; setting `autoRewind`, on by default, synchronised; Settings → Podcasts → Playback): resuming
  after a pause starts a little earlier - from 5 s pause 1 s, from 1 min 3 s, from 10 min 6 s, from 1 h 10 s, from 1 day 15 s; an episode
  started again from its saved position goes back by the time since it was last played (at least 2 s). Not for live episodes. Off: the
  episode continues exactly where it stopped.
- **Podping** (since 3.5.4; `src-tauri/src/podping.rs`, setting `podping`, on by default, per device): many hosts announce new episodes
  through Podping (notices on the Hive blockchain). The program keeps a WebSocket connection to the public Podping stream
  (`wss://api.livewire.io/ws/podping`; reconnects with growing pauses from 5 s to 10 min) and compares the feed addresses of every notice
  with the subscriptions on the device - the list of subscriptions is never sent. A match refreshes that podcast a few seconds later
  (at most once a minute per podcast), with notifications, downloads and Up Next as after a normal refresh. The settings show whether it
  is connected and the last podcast it refreshed. Podcasts without Podping are still refreshed at the usual interval.
- **Release rhythm** (since 3.5.5; `src-tauri/src/rhythm.rs`, column `shows.rhythm`, worked out again after every refresh of a
  podcast): the page of a podcast says how often it comes out and when the next episode is expected ("Weekly (Monday) · usually around
  6:00 · next episode expected: Monday 6:00"). Only real patterns count - daily, weekdays, weekly on one to three fixed days,
  every two weeks, monthly (on a day of the month if it keeps to one); each must hold for at least 75-95 % of the recent releases.
  Anything else says "Comes out irregularly" with the date of the last episode - no rhythm is made up. Trailers, bonus episodes and a
  second episode on the same day do not count. **Seasons**: the history is split into runs at long breaks (at least three weeks and
  three times the usual gap) and where the season number changes; only the current run gives the rhythm, so the breaks do not spoil
  it. After the expected date has passed by more than twice the period (at least two weeks), the podcast is shown as on a break, with
  the date of the last episode and the lengths of its earlier breaks - no date is guessed. When a new season begins and its first
  episodes fit the rhythm of the season before, that rhythm is assumed for it ("new season - next episode expected ..."). **Adaptive
  refresh** (only while automatic refresh is on): around an expected episode the podcast is refreshed every hour (from half an hour
  before the usual hour until six hours after it; without a usual hour every two hours that day); podcasts on a break, and podcasts
  without a rhythm and without a new episode for half a year, are refreshed at most once a day by the automatic rounds. "Refresh all"
  and Podping still refresh everything at once.
  **Declared schedule** (since 3.5.6; `<podcast:updateFrequency>`, column `shows.update_freq`): when a feed states its schedule, it
  comes first ("Weekly (Monday) (according to the podcast)") and the own analysis is the check. Understood are the usual iCalendar
  rules - daily, weekdays (`BYDAY=MO,TU,WE,TH,FR`), weekly and every two weeks with days, monthly, with `BYHOUR`, `UNTIL` and `COUNT`;
  the hour comes from `BYHOUR`, else from `dtstart`. `complete="true"` shows "Finished" and a plan whose `UNTIL`/`COUNT` has passed
  "Season over" (both get no next date and are refreshed like podcasts on a break). If the episodes clearly follow another rhythm
  (the period differs by more than 1.8 times) or the feed's rule is not understood, the own analysis stays and the feed's text is
  shown beside it; if the podcast is overdue as above, it is shown as on a break.
- **Subtitles and read-along** (since 3.5.6; settings `subSize` and `subPos`, per device): made from the timed transcript of the
  playing episode - its sections are split into lines of at most 84 characters (at the ends of sentences, else after commas, else
  between words) that share the section's time by their length. The video window has a "Subtitles" button (kept per device) that
  shows them over the video (small and large window, full screen); the "Read along" button in the bar of the transcript opens a view
  over the whole window with the current line large and the lines around it, a click on a line plays from there, with play/pause,
  back and A−/A+. Size (small to very large) and place (bottom or top) under Settings → Podcasts; both can get keyboard shortcuts.
- **Covers in the right size** (since 3.5.6; `<podcast:images srcset>` and `<podcast:image width purpose>`, columns `image_big`):
  the lists get the smallest offered size of at least 480 pixels (the width of the cover cache), the lock screen, CarPlay and
  Chromecast the smallest of at least 1000 pixels; feeds without sizes keep using their `itunes:image`.
- **Up Next downloaded ahead** (since 3.5.6; settings `qDlOn` - off by default -, `qDlN` and `qDlWifi`, per device;
  `downloads::queue_prefetch`): the first 1-10 episodes of Up Next are downloaded whenever Up Next changes and every minute, by
  default only over connections that are not metered. Each episode is fetched ahead only once per run of the program, so a download
  deleted by hand does not come back at once; played episodes are deleted by the usual download rules.
- **Automatic sleep timer** (since 3.5.6; settings `autoSleep` - off by default -, `autoSleepFrom`/`autoSleepTo`, `sleepLast`):
  playback that starts in the chosen window (22:00-06:00 by default, may span midnight) while no timer runs starts the timer chosen
  last in the sleep timer menu (30 minutes until one was chosen). A bar at the bottom says so for 12 seconds and offers "Cancel",
  which keeps it off until the end of the window.
- **Equalizer** (since 3.5.1; settings `eq` - a preset, `off` by default - and `eqBands`, both per device): Settings → Podcasts →
  Playback offers the presets "Clearer speech", "Less bass", "More bass", "Headphones" and "Small speakers" and five sliders (low shelf
  100 Hz, peaks at 300 Hz, 1 kHz and 3 kHz, high shelf 8 kHz; -12 to +12 dB each) - moving one makes the curve the own one ("Custom").
  The filters are Web Audio `BiquadFilterNode`s in the same chain as "Clearer voices" and "Even out loudness" (section "Sound" in
  `app.js`), with a gain in front that lowers the level by part of the largest lift so that nothing clips; while a slider moves only
  the gains change, without rebuilding the chain.
- **Place and license** (since 3.5.1; columns `place` and `license` of `shows` and `episodes`, JSON or `''`): Podcasting 2.0
  `<podcast:location rel=".." geo="geo:lat,lon" osm="R123">name</podcast:location>` and `<podcast:license url="..">id</podcast:license>`
  appear as buttons on the podcast page and in the episode window. The place offers the map (OpenStreetMap in the browser, by its OSM
  object or coordinates) and "More from this place" (`shows:byPlace`: subscribed podcasts and their episodes with the same place name
  or OSM object); the license opens its text (the given address, or for the SPDX ids of Creative Commons licenses that of the license).
- **Comments** (since 3.5.1; `src-tauri/src/comments.rs`, column `episodes.social`): Podcasting 2.0 `<podcast:socialInteract
  protocol=".." uri=".." accountId=".." priority=".."/>` names a post on a social network where the episode is discussed. The episode
  window and "Now Playing" get a section "Comments"; only a click on "Show comments" asks the server (`eps:comments`). For the protocol
  `activitypub` the post and its replies are read without an account through the public Mastodon API (`/api/v1/statuses/<id>` and
  `/context`; Mastodon, GoToSocial, Akkoma/Pleroma) and shown read-only, indented by their depth in the thread (at most 300 replies,
  kept 5 minutes); other networks and posts that cannot be read get a link to open them in the browser, where one can also reply.
  `protocol="disabled"` shows that the podcaster switched comments off.
- **Versions of an episode** (since 3.4.2; `src-tauri/src/alternates.rs`, columns `episodes.alternates` - JSON of the versions -,
  `alt_choice`, `media_url`, `enc_len`): feeds may offer an episode in other versions (Podcasting 2.0 `<podcast:alternateEnclosure>` with
  `<podcast:source>`), e.g. a smaller Opus file, a higher quality, a video or another language. Settings → Downloads → "Preferred version
  of an episode": the feed's file (default), the smallest file or the highest quality (compared by bit rate, else size / duration; only
  versions of the same kind - audio or video -, of the podcast's language and of a format this system can play take part; Apple's web
  views play no Ogg/Opus/WebM). The episode window offers "Version" to choose a file for this episode only. The chosen file
  (`media_url`, worked out after every feed update, setting change and choice) is used for streaming, downloads and Chromecast;
  `audio_url` stays the feed's file (it identifies the episode for gpodder and the chapter marks). Kept per device.
- **Transcripts made on this device** (since 3.4.2, desktop only; `src-tauri/src/whisper.rs`, table `local_tr`): for episodes without a
  transcript in the feed, the speech recognition Whisper (whisper.cpp through `whisper-rs`) makes one locally - nothing is uploaded.
  Settings → Transcripts: download a multilingual model once from Hugging Face (`ggerganov/whisper.cpp`: "Fast" = tiny 78 MB, "Balanced" =
  base 148 MB, "Accurate" = small 488 MB; checked against its SHA-256), the language (recognised, the podcast's language or a fixed one)
  and "Transcribe new downloads without a transcript automatically" (off by default). "Make transcript" in the episode window, in "Now
  Playing" and in the context menu puts the episode into a queue (one job at a time, progress on the button, a click cancels). The audio
  (the download, else a temporary copy of the file) is decoded with Symphonia to mono 16 kHz in parts of about 10 minutes, each cut at the
  quietest half second of its last 10 seconds. The result is used like a feed transcript (side panel, "Now Playing", following the
  playback, the transcript search) with a note "Made on this device" and a delete button; it is part of backups but not synchronised.
  On x86-64 whisper.cpp is built for AVX2/FMA/F16C (processors from about 2013 on); older processors get a message instead. Not on
  Android/iOS (too slow, battery).
- **Adding new episodes to Up Next by themselves** (since 3.4.0; column `shows.auto_queue` 0 = no, 1 = at the end, 2 = at the top,
  `aq_ts`; `src-tauri/src/updater.rs`, `auto_queue`): set per podcast in its context menu ("Add new episodes to Up Next") or its
  information window. After an update, the new episodes of such a podcast go into Up Next - not on the first load of a feed (the back
  catalogue when subscribing), not if published more than 7 days ago, not if played, not trailers and not if they are in Up Next
  already; several in the order of publication. Settings (Podcasts → Up Next): highest size of Up Next (`queueMax`: no limit, 10, 25,
  50 (default), 100, 200, 500 - once reached, nothing more is added and nothing is pushed out) and "Also download episodes added
  automatically" (`queueDl`, off; the rules of automatic downloads apply). The mode of a podcast is synchronised.
- **Help**: question mark next to the gear, macOS menu "Help" (Cmd+?) and F1 - topics on the left, text on the right, in all languages
  of the UI (`ui/help.js`).
- **Library**: shows, latest episodes, playlists, saved, favorites, downloaded. "Latest episodes" shows the episodes published within the period chosen in the
  settings (since the last update, 24 h, 48 h, 7 days (default), 14 days, last month, unlimited); "since the last update" means published after the
  full update before the most recent one, i.e. the episodes the most recent update brought
- **History**: the episodes heard, most recently heard first ("Heard: today, 14:05"), including episodes heard on other devices (the
  synchronisation passes on the time of listening). An episode can be removed from the history (it comes back when it is heard again),
  "Clear history" hides everything heard so far; positions and "played" stay. Can be switched off (settings, tab "Interface"; on by default)
- **Year in Review** (15 December to 15 January, in January for the year before; only with statistics on): an entry in the sidebar and
  in the macOS menu "View" with the listening time of the year (compared with the year before), episodes and podcasts heard, days with
  podcasts, the longest run of days in a row, new subscriptions, the podcast of the year and the top 5, the year by months and weekdays,
  the record day, the categories, the episode heard longest and the first episode of the year. "Hide review" hides it for that year; the
  settings (tab "Interface") show it again. Computed in the program core from `listen_log` (`stats:review`)
- **Covers**: without a cover image a placeholder appears - the gradient of the color scheme with a white square frame and the logo of the
  app icon in white
- **Recommendations**: personal sections, each a scrolling row of episode cards (every episode appears only once; empty sections are hidden;
  logic in `src-tauri/src/home.rs`): continue listening, up next, next episode of podcasts heard in order, new from your favorites (most listened in the
  last 30 days), not heard in a while, "because you like <category>" (other podcasts of your most listened categories), "new in <language>"
  (only with subscriptions in several languages, for languages with at least 5 podcasts, ranked by your listening habits), available offline,
  for a short break (< 20 min), for the long haul (> 1 hour); without a listening history "new in your subscriptions".
  Also podcasts from outside the subscriptions (after the first two sections, loaded separately): "popular in <category>" for the two
  categories you listen to most and "popular podcasts", from the charts of the Apple directory of your country, without subscribed podcasts
  and the ones you excluded (right click: subscribe / do not suggest again). The view and the outside recommendations can be switched off
  (settings, tab "Interface", next to the view "Discover").
- **Color schemes** (settings, tab "Interface"): petrol (the colors of the app icon, default), red, orange, green, blue, violet, pink
  and gray - each based on two colors (e.g. #003333 / #006666 for petrol) that form the gradient of the cover placeholders (with the frame
  and the logo of the app icon), the playlist covers and the header of the review of the year; buttons, links and marks take a readable shade of them.
  The app icon (`ui/icon.svg`) is the same in every scheme. `npm run icons` generates from it all icon files in `src-tauri/icons/`, each in
  the form its platform asks for (macOS: Apple's icon grid with shadow; iOS: full square; Android: adaptive icon with background,
  foreground and monochrome layer; Windows/Linux: the rounded square), and the mask of the cover placeholders in `ui/styles.css`.
- **Pull to refresh**: at the top of a view, pull further down (touchpad, mouse wheel or touch screen) - updates all podcasts, on a show
  page that show, in "Discover" the list.
- **Chapters**: from the feed (Podlove `<psc:chapters>`), the chapter file of `<podcast:chapters>` (Podcasting 2.0) or the chapter marks
  (ID3 CHAP) of MP3 files (read from the downloaded file or the first bytes on the server). The player shows the current chapter after the
  podcast name and marks the chapters on the progress slider; the chapter list (button in the player or in the episode details) jumps to
  a chapter.
- **Transcripts** (`<podcast:transcript>`: JSON, WebVTT, SRT, HTML, text): shown in the side panel, follow the playback (current section
  marked and kept in view), searchable, a click plays from there; word-by-word files are joined into readable sections. Chapter and
  transcript files are loaded only when needed and kept for 30 days (`src-tauri/src/extras.rs`).
  **Faulty transcripts are repaired** (`src-tauri/src/transcript.rs`): the format is recognised by the content, not by the declared type
  (WebVTT served as text or HTML, JSON as text); the character encoding is detected (BOM, UTF-8, UTF-16, the server's charset, Windows-1252);
  timestamps in many spellings (without fraction, with comma, frames, minutes above 59, `[mm:ss]`, plain seconds); missing or extra blank
  lines, cue numbers in odd places, NOTE/STYLE blocks, HTML entities, stray `<`; unsorted cues are sorted, the repeated lines of rolling live
  captions removed; JSON with other key names, string times, milliseconds, word lists or trailing commas; text and HTML with time marks
  (`00:01:23 …`, `[01:23]`, `Name (00:01:23):`) become timed sections; speaker prefixes (`NAME:`, `[Name]`) are recognised. A repaired
  transcript says so in the panel.
- **Transcript search** (view "Transcripts", `src-tauri/src/trindex.rs`): searches the transcripts of the subscribed podcasts; every hit shows
  the passage with its time, a click plays from there. The normal search can include transcripts too (search options). The search index
  (SQLite FTS5) is filled in the background: the transcripts of the episodes of the last year, ten per minute, not over metered
  connections (settings, tab "Other").
- **Live broadcasts** (`<podcast:liveItem>`, since 3.3.1; table `live_items`): broadcasts a show announces in its feed are listed on its
  show page (section "Live": running ones with a red dot, announced ones with their start, ended ones of the last 30 days, at most 3).
  "Listen live" plays the stream in the player - without position, statistics, chapters or bookmarks, the remaining time shows "LIVE"; private
  feeds stream with their login through the media server (`/<secret>/l/<id>`). "Open page" opens `<podcast:contentLink>` (or the
  `<link>`) in the browser. Running broadcasts of subscribed shows are listed at the top of the start page ("Live now"), and a notification
  tells when one goes live (with "New episodes" notifications on and notifications of the show not switched off).
- **Podroll** (`<podcast:podroll>`, since 3.3.2; `src-tauri/src/podroll.rs`, columns `shows.podroll` and `shows.pod_guid`): the podcasts a
  show recommends in its feed appear on its page ("Recommended by <show>", a row of cards; subscribed ones are marked and open directly)
  and, for all subscriptions together, on the start page ("Recommended by your podcasts": only podcasts not subscribed yet, the most
  recommended first; hovering shows which subscriptions recommend them). A feed names them by feed address and/or `<podcast:guid>`; they
  are looked up among the known shows, in Podcast Index (guid, only with a Podcast Index key) or by loading their feed, and cached for 30
  days. Settings, tab "Interface": "Show podcasts that podcasts recommend in their feeds (podroll)" (on by default) - off, nothing is
  shown or looked up.
- **Support links** (`<podcast:funding>`, since 3.3.1; column `shows.funding`): the ways to support a show named in its feed (donations,
  memberships; only http/https addresses, at most 10) are shown as buttons "Support" on the show page and open in the browser.
- **Seasons and trailers** (`<itunes:season>`, `<itunes:episode>`, `<itunes:episodeType>`, `<podcast:season>`, `<podcast:episode>`): the show page
  offers a choice of seasons (the episodes of a season in their order) and shows the trailer at the top; episodes show season and number,
  trailers and bonus episodes are marked.
- **Chromecast and AirPlay** (button in the player, `src-tauri/src/cast.rs`): the devices with Google Cast in the network are found by mDNS;
  the program talks to them directly (Cast protocol over TLS, Default Media Receiver). The player controls the device as if it played
  locally (pause, skipping, speed, chapters, Up Next); "This device" goes on locally at the same point. The device loads the episode from
  its address in the feed. On macOS the same menu offers AirPlay (the system's device picker).
- **Android** (`src-tauri/src/mobile.rs`, native part in `src-tauri/android`, added to the generated project by `tools/android-extras.mjs`):
  a foreground service keeps the playback running with the screen off (with wake and Wi-Fi locks while playing); media session with
  notification, lock screen controls and headset/Bluetooth buttons; home screen widget; Android Auto (Up Next, Continue listening, latest
  episodes - the program has to be open on the phone; test versions need "Unknown sources" in the developer settings of Android Auto).
  iOS (since 3.5.4, `src-tauri/src/carplay.rs` and the Swift package `src-tauri/ios/CarPlay`): CarPlay shows the same three lists as
  tabs (with cover, time left and progress; the playing episode is marked); a tap plays the episode and opens "Now Playing", whose
  buttons work through the Media Session of the player. Needs a build with Apple's CarPlay entitlement (see "Builds on GitHub").
- **Own chapters** (since 3.5.5; `src-tauri/src/mychapters.rs`, column `episodes.my_chapters`): for episodes without chapters of
  the publisher - and local audio books - the tab "Chapters" of the playing episode offers "Set chapter here" (a name is suggested; a
  table of contents made from the transcript is taken over as the start). Own chapters can be renamed and deleted (deleting the last
  one brings back what was shown before), replace the other chapters wherever chapters are used (list, progress bar, skipping by
  chapter, sleep timer), are synchronised with the other devices like notes (not for local podcasts) and can be exported - like every
  chapter list - as a Podcasting 2.0 chapter file (JSON, version 1.2.0; iOS: Files app, folder "Chapters"). Keyboard action "Set a
  chapter at the current position" (no key by default).
- **Reminders "Listen later"** (since 3.5.5; `src-tauri/src/reminders.rs`, table `reminders`, per device): the menu of an episode
  offers "Listen later..." - in an hour, this evening, tomorrow morning, at the weekend or a time of one's own. When it is due (checked
  every minute; one that came due while the program was closed rings at the next start) a notification appears - on Android with a
  "Play" button - and a bar in the window with "Play" and "Later" (an hour). Episodes with a reminder show a small clock; all reminders
  are listed at the top of "Saved".
- **People in other podcasts** (since 3.5.5; needs the Podcast Index key of the build): the page of a person can search Podcast Index
  for episodes with that person in all podcasts it knows (its search by person). Only on a click - the name is all that is sent; a hit
  opens its podcast (as a preview if it is not subscribed) with the episode found.
- **Picture in picture** (since 3.5.5): the video window of video podcasts has a button that keeps the video in a small window of the
  system in front of other programs - Windows (Chromium API), macOS, iPhone and iPad (WebKit presentation mode) and Android (the
  window of the program becomes the small window, `MediaPlugin.pip`; only the video is shown then). Linux (WebKitGTK) has none.
- **Quick actions and Siri** (since 3.5.5; `src-tauri/src/shortcuts.rs`): on Android (dynamic shortcuts) and iPhone (shortcut items) a
  long press on the app icon offers "Continue Listening" (plays the last episode on), "Latest Episodes" and "Up Next" in the language of
  the program. On the iPhone the places the user uses are donated as activities (NSUserActivity, `isEligibleForPrediction`): Siri
  suggests them, and the Shortcuts app can give them a phrase of one's own. The Swift part adds the needed methods to the app delegate
  of Tauri at the start; with the CarPlay scene manifest iOS may route them differently (not tested on a device).
- **Bookmarks and notes** (since 3.1.0, `src-tauri/src/bookmarks.rs`): the flag in the player sets a bookmark at the current position
  (with an optional note; the key B sets one without asking). The view "Bookmarks" lists all of them (newest first, searchable by note,
  episode and podcast), the side panel (tab "Bookmarks") and the episode details those of one episode, and the progress slider marks those
  of the playing episode; a click plays from the place, notes can be edited and bookmarks deleted. Bookmarks are synchronised across
  devices (field `marks` of the sync file, newest version per bookmark wins, deletions are passed on); episodes with bookmarks are not
  cleaned up.
- **Sound** (since 3.1.0; settings, tab "Podcasts", section "Playback", both off by default): "Even out loudness" (compressor, make-up
  gain and limiter) and "Clearer voices" (high-pass at 80 Hz, slight cut at 200 Hz, lift at 2.5 kHz) with the Web Audio API. Web Audio
  needs media that allow it (CORS), so once it is in use every episode is played through the local media server, which passes streams
  through (`/<secret>/s/<episode id>`, with Range requests) and allows it.
- **Sleep timer fade** (since 3.1.0; settings, tab "Podcasts", off by default): during the last minute of a timer the volume sinks slowly;
  a bar offers "+5 min", and any key or the timer menu extend it too. On Android, shaking the phone can extend it as well (own setting,
  acceleration sensor in `MediaPlugin.kt`, only on while a timer runs).
- **Private feeds** (since 3.1.0, `src-tauri/src/auth.rs`): feeds protected by a user name and password (HTTP Basic). If the server
  answers 401 when the feed is added, the "Add feed" window asks for the login ("This feed needs a login" also opens the fields at once);
  the info window of the podcast can change or remove it. The password goes into the key store of the system (on Android, which has none,
  into the database); the login is not synchronised. It is sent with the feed only to the host of the feed, with downloads and streams
  to that host and other hosts of the same domain; private episodes are streamed through the local media server, which adds it.
  Episodes of private feeds cannot be cast if their server needs the login.
- **Backup and restore** (since 3.1.1, `src-tauri/src/backup.rs`; settings, tab "Backup"): "Create backup…" saves one file
  (`Podcasts-Backup-<date>.podcastsbackup`: gzip with a line of JSON - description and settings - followed by a copy of the SQLite
  database) with the subscriptions, listening progress, Up Next, playlists, bookmarks, statistics and settings. Not included: downloaded
  episodes, passwords and keys (the logins of private feeds keep only the user name), the setup of the synchronisation, and data that is
  loaded again by itself (transcript index, cache). "Restore from file…" shows when and on which device the backup was made, asks, then
  replaces the data while the program runs (SQLite's backup function) and loads the UI anew; the settings of this device (device id,
  download folder, synchronisation) and its logins of private feeds stay, downloaded files that are still there are found again.
  Optional (off by default): an automatic backup once a week into the folder `Backups` of the data folder (iOS: Files app), the newest five
  are kept and listed for a restore. On Android the files are read and written through the system's file dialogs (`content://`
  addresses, copied by the native part).
- **People** (`<podcast:person>`): hosts on the show page, hosts and guests in the episode details; a click opens the person with their
  podcasts and the episodes in which they appear. People, transcripts and chapters are read also if a feed binds the Podcasting 2.0 /
  Podlove namespace to another prefix. (Apple Podcasts shows its own, automatically created transcripts and the people entered in Apple
  Podcasts Connect - neither is part of the feed, so other apps cannot show them.)
- **Start view**: settings, tab "Interface" - the view shown when the program starts (default "Shows"; without subscriptions "Discover").
  Start times are written to `startup-times.json` in the data folder (for finding slow starts).
- **Updates**: looks for a newer release on GitHub (after the start and once a day, can be switched off; "Check now" in the
  settings, tab "Other") and shows a notice at the bottom of the sidebar. On macOS, Windows and Linux (AppImage, .deb, .rpm) the new
  version is downloaded in the background, its signature checked against the key built into the program, and installed when the program
  quits ("Download updates automatically", on by default); "Restart and update" installs it right away (`src-tauri/src/update.rs`, Tauri's
  updater plugin, see "Builds on GitHub" for the key). Without the key, on Android/iOS and for development builds only the link to the
  release page is shown. Needs release information that can be read without signing in (a public repository).
- **Sharing with a time**: "Share" in the menu of an episode, at a bookmark or with a shortcut - a text with title, show, the link to the
  episode's web page and the audio address with `#t=<seconds>` (media fragment; browsers and many players start there). The time is
  filled in for the playing episode and for bookmarks and can be changed. Copy text, copy link, or the share sheet of the system where
  the WebView offers one.
- **Own keyboard shortcuts**: settings, tab "Keyboard" (desktop) - the keys of the player (play/pause, skip back/forward, next episode,
  bookmark, share, faster/slower, louder/quieter, mute, sleep timer, search; since 3.5.4 also previous/next chapter, show or hide
  chapters and transcript, Now Playing, mini player, mark as played and share the current place as a quote, since 3.5.5 set an own
  chapter - these have no key until one is assigned) can be changed; click a key and press the new combination
  (with Ctrl/Alt/Shift/Cmd), Backspace removes it. Combinations of the menu and of text editing are reserved; a combination already used
  moves to the new action. Stored per device (setting `keys`).
- **Accessibility** (`ui/a11y.js`): everything works with the keyboard - Tab reaches every control (clickable rows, tiles and cards act as
  buttons), Enter/Space activate, the arrow keys move between the entries of lists and grids (Home/End: first/last), the context menu key
  or Shift+F10 opens the menu of an entry, menus have arrow keys and first-letter search, windows keep the focus inside and give it back
  when closed, "Skip to content" and F6 (next area: sidebar, content, player) jump between the areas. Screen readers get named areas,
  names for icon buttons, episode rows read as one sentence (title, podcast, date, length, state), slider values as text and
  announcements of messages (errors at once), new views and chapter changes through live regions. Settings, tab "Accessibility" - all
  **off by default**, the system settings are not taken over: font size 90-175 % (zoom of the window), clear focus ring, higher
  contrast (WCAG AA), states also as symbols/text, reduced motion, longer messages. Stored per device.
- **Top bar**: once a view is scrolled, a translucent, blurred bar (light or dark) shows the title of the view; the gear for the settings
  sits in it.
- **Player**: configurable skip buttons (5-120 s), speed 0.25-2x (capsule button of fixed size, as high as the other player buttons), sleep timer (including "end of episode" and, since 3.5.5, "end of chapter", "after 2 chapters" and "after 3 chapters" - counted
  from the playing chapter; the timer ends quietly if another episode starts), volume, media keys,
  playback position stored per episode, output device selectable (button in the player and settings, tab "Other"; remembered per device,
  used again when it is connected again). Playing on after a pause: a streamed episode is loaded anew from its feed address after a pause of more than 2 minutes
  (tracking redirects often lead to addresses that expire, and servers close idle connections), and every start is watched - if the
  playback does not get going within 7 seconds, the source is loaded again at the same position (or the position a jump was going to);
  a click on the episode title in the player opens its information, a click on the podcast name
  opens its show page. Video podcasts are shown large, small (floating) or full screen; opening a view while the video is large switches
  it to the small window, which can be moved by its title bar and resized at its edges and corners (its place is remembered)
- **Downloads** for offline listening (own folder, 1-5 parallel downloads), optionally automatic for new episodes of a show.
  Every podcast gets its own sub folder named after it (characters that are not allowed in folder names are replaced by a space or removed);
  the "Downloads" view (running downloads first, then the downloaded episodes) can be filtered by podcast, language, category and played/unplayed (the last one only if both kinds exist) and sorted (default: newest download first).
  With the setting "delete after playing" a download is removed when the episode is played to the end, or counts as played (at least 90 % played and less than 90 seconds left), or is marked as played; episodes marked "Keep permanently" in their menu (shown with a pin) and episodes that were already played when they were downloaded are kept.
  **Download rules** (settings, tab "Downloads"; `apply_rules` in `src-tauri/src/downloads.rs`): delete played downloads never, right after playing or
  1-30 days after playing; keep only the newest N downloads per podcast (the info window of a podcast can set its own number, column
  `shows.dl_keep_n`); storage limit in GB (above it played downloads are deleted, the longest played first; if that is not enough,
  automatic downloads wait). Saved episodes, episodes marked "Keep permanently", episodes in "Up Next" and the episode in the player are
  never deleted by the number per podcast or the limit. Automatic downloads can be limited to Wi-Fi/LAN (mobile data, tethering and
  connections marked as metered in the system are detected in `src-tauri/src/netkind.rs`) and to a time window; waiting episodes are kept in
  `dl-pending.json` and load as soon as it is allowed (checked every minute)
- **Show overview**: filter by language, category, publisher (several at once, including "Not specified" for podcasts without a
  publisher), last update and unplayed episodes; on a show page a click on the publisher or the category opens the overview filtered by it; sort by name or last update (default: name A-Z); right click on a show to refresh it,
  play/download its latest episode, edit its information (changes survive feed updates and can be reset to the feed values) or unsubscribe
- **Synchronisation across devices** without an own server (settings, tab "Sync"): through a folder that a sync service keeps the same
  on all devices - choose the same folder on every device. iCloud Drive, OneDrive, Dropbox, Google Drive and Nextcloud, ownCloud and
  services based on them (e.g. sciebo) are offered directly when they are found (their folders, configuration files of their desktop
  clients and ~/Library/CloudStorage on macOS are looked at); any other folder works too (e.g. Syncthing). Synchronised: subscriptions,
  playback position, played, saved, "Up next", playlists and the per-podcast settings (download automatically, notifications); with the option
  "Sync settings" also the program settings (language, appearance, skip distances, updates, notifications, ...) - not the ones that
  belong to a device (download folder, parallel downloads, sync folder). Downloads stay on each device. Every device writes only its own file (`Mediaverse Podcasts Sync/<device id>.json.gz`) and reads the others; per value the newest change
  wins (time stamps set by database triggers). Podcasts subscribed elsewhere are loaded, episodes not known yet are fetched by updating
  their podcast. The own file is written 10 s after a change (while playing at most every 2 minutes) and when quitting; the other files
  are read when the folder reports a change and every minute. iCloud files that are only in the cloud are requested (macOS).
- **Synchronisation through WordPress** (settings, tab "Sync", next to the folder; since 2.2.0): the plugin "AUTEVICO Mediaverse
  Podcasts Sync" (`wordpress/mediaverse-podcasts-sync`, attached to every release as `mediaverse-podcasts-sync.zip`) turns an own WordPress website into the sync
  server. Each WordPress user has their own synchronisation; the plugin's page (Settings → Synchronisation) sets the sync password, lists
  the registered devices (remove = the device has to be registered again), the address, the interval (1-60 minutes, to lower the load of
  the server), the largest data per device and who may synchronise (roles and/or single users). In the app: address, user name and sync
  password -> the app shows a registration code that is entered in WordPress; only then does the device get access. End-to-end encrypted:
  from the password the app (and the plugin's page, in the browser) derive with PBKDF2 (600,000 rounds) a key that proves the password
  (WordPress stores only a hash of it) and a key that encrypts the sync file with AES-256-GCM, which never leaves the devices. Every
  device has an Ed25519 key pair and signs every request (time stamps strictly increasing, no replay). A new password in WordPress
  deletes the stored data; every device asks for the new password and sends its data again. The keys of the device are stored with the
  key store of the system (Keychain, Windows Credential Manager, Secret Service), the password itself not at all. Runs as a second
  instance of the sync engine (`src-tauri/src/sync.rs`) with the storage of `src-tauri/src/wpsync.rs`. Plugin languages: the same as the app (`languages/*.po/.mo`; `tools/po2mo.py` compiles the .mo files).
- **Sync with podcast apps (gpodder protocol)** (settings, tab "Sync"): subscriptions and playback positions with apps on other
  devices such as AntennaPod (Android) - through a Nextcloud with the app "GPodder Sync" or gpodder.net / a compatible server (e.g.
  oPodSync). Runs in the background (`src-tauri/src/gpodder.rs`): every 15 minutes, 2 minutes after a change, after a full update and on request.
  The first synchronisation joins both subscription lists; afterwards subscribing/unsubscribing and positions (newest wins; an episode
  played to the end counts as played) go both ways. The password is stored encrypted with the key store of the system (Keychain, Windows Credential Manager, Secret Service).
- **Statistics**: listening time, episodes/podcasts heard, top 5 podcasts and categories for several periods (can be switched off; the
  Year in Review is made from them)
- **OPML import/export**: both open a selection dialog with the option "All" (checked at the start) and lists of languages and categories.
  The import also lists the new podcasts in a collapsible list, each with its own checkbox (a podcast excluded by the language/category
  selection is shown dimmed), and the filters of languages and categories sit inside that list below the podcasts; only the checked ones
  are imported.
  The import first analyses the file (every feed is downloaded once to learn its language and categories) and never adds a podcast that is
  already subscribed (also not duplicates inside the file or the same podcast under another URL); only http(s) addresses are accepted.
  Feeds that fail during the analysis get a second attempt; the ones that still fail are listed by name in a collapsible list.
  A "check again" link next to that list tries them once more (a single attempt per click) (e.g. after the connection or the server is back) and updates the lists and numbers.
  While the import is running in the background, a hint with the progress is shown in the sidebar
- **macOS menu bar**: own menu in the language of the UI (Podcasts, File, Edit, View, Playback, Window, Help) with shortcuts:
  Cmd+, settings, Cmd+N add feed, Cmd+R refresh all, Cmd+1...9 views (the views that are switched on), Cmd+F search, Cmd+Left/Right skip, Cmd+? help.
  On Windows and Linux (no menu bar) the same shortcuts work with Ctrl (plus F5 = refresh all, F1 = help)
- **Operating system integration**: macOS - closing the window only hides it (playback goes on, the Dock icon brings it back), the
  window content reaches into the title bar. All systems - media keys and the media controls of the system (Control Center on macOS,
  media overlay on Windows, MPRIS on Linux) through the Media Session of the WebView; download progress on the taskbar button / Dock
  icon; the computer does not go to sleep while playing or downloading; a second start brings the running program to the front
- **Unreadable feeds**: if a feed arrives but cannot be read, the "Add feed" window offers to save it to a file for analysis
- **Settings** (gear at the top right), in four tabs: Interface (language, appearance system/light/dark, button color, the views
  "Recommendations", "Discover" and "History" on/off, recommendations from podrolls on/off, the Year in Review in its season, start view), Podcasts (update interval, period of "Latest episodes", update at startup, ask before unsubscribing,
  Discover on/off, reset of hidden podcasts), Downloads (folder, parallel downloads, download rules), Other (skip distances, statistics)


## How it works

- **One program core, one interface.** The core (`src-tauri/src`) holds the database, the settings, the network and the files; the
  interface (`ui/`) calls it through one command (`call` with the name of a channel, see `commands.rs`) and receives its events
  (`data:changed`, `dl:progress`, ...). `ui/bridge.js` turns this into the object `window.podcasts` that `ui/app.js` uses.
- **Nothing blocks the window.** Everything that takes time runs asynchronously in the core: updating (6 feeds at a time, conditional
  requests with `If-None-Match`/`If-Modified-Since`; a feed whose text has not changed - fingerprint `feed_hash` - is neither parsed nor
  written again), downloads, directory requests, the synchronisation. Database access runs on worker threads: one connection writes,
  a pool of read-only connections reads (SQLite in WAL mode, so reading never waits for writing). The synchronisation compares first and
  then writes only the changes, 300 at a time.
- **Covers** are loaded once through the protocol `podcasts-art`, scaled down to 480 pixels and kept on disk (`ArtCache/`); covers that
  cannot be loaded are not requested again for an hour.
- **Downloaded episodes** are played through a small media server of the core on the local loopback address (with seeking, protected
  by a random secret in the address). It also passes streams through for private feeds and the sound processing (see above).
- **After data changes** the views are not built anew: episode lists update in place (only changed rows, scroll position kept), the
  rest of a view through its own function; the core names what changed.
- **The start** stays light: the work of the start (update at startup, synchronisation, clean-up of left-over files) begins only after
  the first view is on screen.

## Data

Stored in the data folder of the program (Windows `%APPDATA%\com.autevico.mediaverse.podcasts`, macOS
`~/Library/Application Support/com.autevico.mediaverse.podcasts`, Linux `~/.local/share/com.autevico.mediaverse.podcasts`):
`podcasts.db`, `settings.json`, `Downloads/`, `ArtCache/`, `Backups/` (automatic backups). Inside `Downloads/` (or the chosen download folder) the episodes are stored
as `<podcast name>/<episode id>.<extension>`. "Downloads -> Open folder" shows the downloads. Passwords and keys of the synchronisation
and the logins of private feeds are kept in the key store of the system.

## Structure

```
ui/                   interface: index.html, styles.css, app.js, a11y.js (accessibility), bridge.js (connection to the core), help.js,
                      i18n-a.js / i18n-b.js / i18n-c.js (translations), icon.svg (the app icon, source of every icon file)
src-tauri/src/
  lib.rs              start: window, protocols, timers
  commands.rs         the interface to the UI (every channel)
  core.rs             central state: database, settings, HTTP clients, folders
  db.rs               SQLite schema and the queries of the episode lists
  settings.rs         settings and their validation
  feedparse.rs        reading RSS/Atom feeds and OPML files (tolerant of malformed XML)
  feeds.rs            loading and storing feeds (network, encoding, duplicates, moved/unreachable feeds)
  updater.rs          updating podcasts, notices of new episodes
  downloads.rs        downloads and download rules, Up Next downloaded ahead (since 3.5.6)
  netkind.rs          kind of the internet connection (metered or not)
  directory.rs        Apple directory and Podcast Index (charts, search, trends)
  home.rs             the sections of 'Recommendations'
  podroll.rs          podroll: the podcasts recommended in the feeds (looking them up, start page section)
  smartlist.rs        smart playlists: their rules and the SQL made from them
  groups.rs           groups of the podcasts: clean names, list, rename/merge, delete
  alternates.rs       other versions of the media file: which file is played and downloaded
  playlistshare.rs    sharing playlists: podcast lists (Podcasting 2.0) and M3U8 out, podcast lists in
  comments.rs         comments on episodes (<podcast:socialInteract>, Mastodon API for ActivityPub posts)
  clips.rs            own clips: lossless MP3 frame cutting, other formats decoded to WAV
  appimport.rs        import of subscriptions and listening history from AntennaPod, Pocket Casts and Apple Podcasts
  planner.rs          listening time planner (fills a time span with unplayed episodes)
  local.rs            local audio files and audio books: folders as podcasts, tags, covers, MP4 chapters
  toc.rs              table of contents from transcripts (TextTiling, keyword titles)
  notesexport.rs      notes and bookmarks as Markdown, saving quote pictures
  podping.rs          Podping: WebSocket stream of feed updates, refreshing the podcasts it names
  carplay.rs          CarPlay (iOS): lists and player state to the Swift part, its actions to the UI
  mychapters.rs       own chapters: cleaning, saving, Podcasting 2.0 chapter file
  rhythm.rs           release rhythm: patterns, seasons and breaks, expected next episode, the schedule a feed declares (since 3.5.6)
  reminders.rs        reminders 'Listen later' (checked every minute)
  shortcuts.rs        quick actions of the app icon and Siri suggestions (Android/iOS)
  whisper.rs          transcripts made on this device: models, queue, decoding, speech recognition
  extras.rs           chapters and transcripts (loading, caching, choosing the best transcript file)
  transcript.rs       reading and repairing transcripts (JSON, WebVTT, SRT, HTML, text)
  trindex.rs          search index of the transcripts (background loading, FTS5)
  bookmarks.rs        bookmarks with notes (and their synchronisation)
  auth.rs             logins of private feeds
  backup.rs           backup and restore of all data
  cast.rs             Chromecast (mDNS search, Cast protocol)
  mobile.rs           bridge to the native Android part (and to CarPlay on iOS)
  media.rs            covers (protocol podcasts-art) and the local media server
  opml.rs             OPML import and export
  platform.rs         macOS menu, dialogs, notifications, taskbar progress, keeping the computer awake
  sync.rs             synchronisation across devices (folder or WordPress)
  wpsync.rs           storage, keys and registration of the synchronisation through WordPress
  gpodder.rs          synchronisation with podcast apps (gpodder protocol)
  syncctl.rs          control of all synchronisations
  secrets.rs          passwords in the key store of the system
  candidates.rs       folders of sync services (iCloud Drive, OneDrive, Dropbox, ...)
  update.rs           newer versions: notice, download, signature check and installation
  cleaner.rs          clean-up at the start
  util.rs             small helpers
src-tauri/icons/      icon files of every platform (generated by npm run icons)
src-tauri/android/    native part of the Android version (Kotlin: plugin, playback service, widget, reminders and quick actions; resources)
src-tauri/Info.ios.plist  additions to the Info.plist of the iOS/iPadOS version
src-tauri/ios/CarPlay/    Swift package of the iOS version (linked by build.rs): CarPlay, since 3.5.5 also quick actions and Siri
src-tauri/windows/    Windows setups: installer.nsi (.exe) with lang/ (installer texts Tauri has none for), main.wxs (.msi) with msi/
                      (its texts per language) and merge-msi.ps1 (one .msi with all languages)
tests/e2e/            end-to-end test
tools/                make-icons.mjs (icons), android-extras.mjs (native Android part into the generated project), po2mo.py (translations of the WordPress plugin), translations-xlsx.py (overview of
                      all translations)
docs/translations.xlsx  overview of all translations; kept up to date by the workflow .github/workflows/translations.yml on every
                      push to main that changes a translation
wordpress/mediaverse-podcasts-sync/   WordPress plugin "AUTEVICO Mediaverse Podcasts Sync" (PHP, REST interface, settings page,
                                      translations)
```

## Conventions

All code comments are written in English and are kept up to date and extended with every change.
All corners use the same radius (`--radius` in styles.css); only round elements and entries inside menus deviate.
For testing, the environment variable `PODCASTS_DATA=<folder>` keeps all data in a separate folder, and `PODCASTS_MAC_MENU=1` builds
the macOS menu on other systems.
