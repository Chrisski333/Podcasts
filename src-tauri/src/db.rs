//! Database layer of AUTEVICO Mediaverse Podcasts: the library lives in one SQLite file (podcasts.db in the data folder).
//!
//! Contents of this module:
//!   * the schema (tables, indexes and the triggers of the synchronisation across devices)
//!   * the connections: one connection for writing and a few read-only connections. SQLite in WAL mode lets the readers work while the
//!     writer writes, so long queries (recommendations, searches in large libraries) never wait for a feed update and vice versa.
//!   * helpers that turn rows into JSON objects (the UI receives every row as an object with the column names as keys)
//!   * the queries of the episode lists (scope / count / range) and the search in the subscribed shows
//!
//! All database work is synchronous (rusqlite); callers on the async side run it through [`Db::read`] / [`Db::write`], which move it onto
//! a blocking thread so that the asynchronous runtime (network, timers, events) never stalls.

use anyhow::Result;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, OpenFlags, Params};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Table schema. 'IF NOT EXISTS' makes creating it on every start harmless.
const SCHEMA: &str = r#"
-- Shows (podcasts). A row also exists for non-subscribed previews (subscribed = 0).
CREATE TABLE IF NOT EXISTS shows(
  id INTEGER PRIMARY KEY,
  -- Address of the RSS feed (unique)
  feed_url TEXT NOT NULL UNIQUE,
  title TEXT NOT NULL DEFAULT '',
  author TEXT DEFAULT '',
  description TEXT DEFAULT '',
  image_url TEXT,
  link TEXT,
  -- Copyright notice from the feed
  copyright TEXT NOT NULL DEFAULT '',
  -- Language code of the feed's main language, e.g. 'en' ('' = unknown)
  language TEXT NOT NULL DEFAULT '',
  -- Categories as a JSON array of names, e.g. ["News","Technology"]
  cats TEXT NOT NULL DEFAULT '[]',
  -- JSON object { field: true } of the fields the user edited manually (feed updates do not overwrite them)
  user_edits TEXT,
  -- 1 = video podcast
  is_video INTEGER NOT NULL DEFAULT 0,
  -- 1 = subscribed
  subscribed INTEGER NOT NULL DEFAULT 0,
  -- 1 = download new episodes automatically
  auto_download INTEGER NOT NULL DEFAULT 0,
  -- Time of subscribing (ms since 1970)
  added_at INTEGER NOT NULL DEFAULT 0,
  -- Time of the last successful update of the feed
  last_refresh INTEGER,
  -- ETag / Last-Modified of the feed for conditional requests (the server answers just 304 if nothing changed)
  etag TEXT,
  last_modified TEXT,
  -- Update failures since the last successful update: number of failed attempts in a row, time of the first and the last of them, the
  -- last error message and fail_perm = 1 if that error points to a feed that is gone for good (see is_dead in feeds.rs)
  fail_count INTEGER NOT NULL DEFAULT 0,
  first_fail INTEGER,
  last_fail INTEGER,
  last_error TEXT,
  fail_perm INTEGER NOT NULL DEFAULT 0,
  -- Fingerprint of the feed text at the last update (see feedparse.rs): an unchanged feed is neither parsed nor written again
  feed_hash TEXT,
  -- 1 = show a notification when new episodes of this show arrive (if notifications of new episodes are on in the settings)
  notify INTEGER NOT NULL DEFAULT 1,
  -- Own number of downloads kept for this podcast (NULL = the setting dlKeepN)
  dl_keep_n INTEGER,
  -- Time stamps of the synchronisation across devices (see SYNC_FIELDS below)
  sub_ts INTEGER NOT NULL DEFAULT 0,
  auto_ts INTEGER NOT NULL DEFAULT 0,
  notify_ts INTEGER NOT NULL DEFAULT 0,
  -- Links to support the show from the feed (<podcast:funding>) as a JSON array [{ url, text }]
  funding TEXT NOT NULL DEFAULT '[]',
  -- The show's own global id from the feed (<podcast:guid>, lower case; '' if none) and the podcasts it recommends (<podcast:podroll>)
  -- as a JSON array [{ guid, url }] (see podroll.rs)
  pod_guid TEXT NOT NULL DEFAULT '',
  podroll TEXT NOT NULL DEFAULT '[]',
  -- Place and license of the podcast from the feed (<podcast:location>, <podcast:license>; JSON of feedparse::Place / License, '' = none;
  -- since 3.5.1)
  place TEXT NOT NULL DEFAULT '',
  license TEXT NOT NULL DEFAULT '',
  -- Release rhythm worked out from the dates of the episodes (JSON of rhythm::Rhythm, '' = not worked out yet; since 3.5.5, see
  -- rhythm.rs): shown on the podcast page and used to update the podcast more often around the expected next episode
  rhythm TEXT NOT NULL DEFAULT '',
  -- The schedule the podcast declares (<podcast:updateFrequency>, JSON of feedparse::UpdateFreq, '' = none; since 3.5.6) and its cover in
  -- a large size (<podcast:images>, '' = none - then image_url) for Chromecast, the lock screen and CarPlay
  update_freq TEXT NOT NULL DEFAULT '',
  image_big TEXT NOT NULL DEFAULT '',
  -- Put new episodes into 'Up next' by themselves: 0 = no, 1 = at the end, 2 = at the top (see updater::auto_queue); aq_ts = its time
  -- stamp of the synchronisation
  auto_queue INTEGER NOT NULL DEFAULT 0,
  aq_ts INTEGER NOT NULL DEFAULT 0,
  -- Own groups of the podcast (JSON array of names, see groups.rs); groups_ts = its time stamp of the synchronisation
  groups TEXT NOT NULL DEFAULT '[]',
  groups_ts INTEGER NOT NULL DEFAULT 0
);
-- Fast access to the subscribed shows
CREATE INDEX IF NOT EXISTS idx_shows_sub ON shows(subscribed);

-- Episodes. Together with show_id the guid (unique id from the feed) forms the key - so episodes are not created twice on updates.
CREATE TABLE IF NOT EXISTS episodes(
  id INTEGER PRIMARY KEY,
  show_id INTEGER NOT NULL REFERENCES shows(id) ON DELETE CASCADE,
  guid TEXT NOT NULL,
  title TEXT NOT NULL DEFAULT '',
  snippet TEXT DEFAULT '',
  description TEXT DEFAULT '',
  -- Publication date (ms since 1970)
  pub_date INTEGER NOT NULL DEFAULT 0,
  -- Length in seconds (0 = unknown)
  duration INTEGER NOT NULL DEFAULT 0,
  -- Address of the audio/video file
  audio_url TEXT NOT NULL,
  mime TEXT,
  is_video INTEGER NOT NULL DEFAULT 0,
  image_url TEXT,
  season INTEGER,
  episode_no INTEGER,
  -- Name of the season (<podcast:season name>) and kind of episode ('trailer', 'bonus' or '' for a normal one) - see the show page
  season_name TEXT,
  ep_type TEXT NOT NULL DEFAULT '',
  -- 1 = played
  played INTEGER NOT NULL DEFAULT 0,
  -- Playback position in seconds
  position REAL NOT NULL DEFAULT 0,
  -- Time of the last playback (for 'Continue listening' and 'History')
  last_played INTEGER,
  -- 1 = saved
  saved INTEGER NOT NULL DEFAULT 0,
  saved_at INTEGER,
  -- Download state: NULL, 'queued', 'downloading' or 'done'; dl_path = file on disk, dl_size/dl_at = size/time
  dl_state TEXT,
  dl_path TEXT,
  dl_size INTEGER,
  dl_at INTEGER,
  -- 1 = keep this download permanently: it is never deleted automatically (set by the user, or automatically for episodes that were
  -- already played when they were downloaded)
  dl_keep INTEGER NOT NULL DEFAULT 0,
  -- chapters_url = address of the chapter file (Podcasting 2.0), chapters_inline = chapters given in the feed (Podlove, JSON
  -- [{ start, title, url, img }]), transcripts = transcript files (JSON [{ url, type, lang, rel }]) - see extras.rs
  chapters_url TEXT,
  chapters_inline TEXT,
  transcripts TEXT,
  -- Time stamps of the synchronisation across devices (see SYNC_FIELDS below)
  pos_ts INTEGER NOT NULL DEFAULT 0,
  played_ts INTEGER NOT NULL DEFAULT 0,
  saved_ts INTEGER NOT NULL DEFAULT 0,
  -- Time of the playback up to which the episode is hidden in 'History' (removed from the history by the user; it comes back when it
  -- is heard again, because last_played is then newer)
  hist_hide INTEGER NOT NULL DEFAULT 0,
  -- Time of the playback up to which the episode is hidden in 'Continue listening' (menu 'Don't show again' in 'Recommendations'; it
  -- comes back when it is heard again and again not finished, because last_played is then newer). Synchronised across devices.
  cont_hide INTEGER NOT NULL DEFAULT 0,
  -- Own rating of the user: 1-5 stars, 0 = not rated ('Favorites'); rating_ts = time stamp of the synchronisation
  rating INTEGER NOT NULL DEFAULT 0,
  rating_ts INTEGER NOT NULL DEFAULT 0,
  -- Own note of the user about the episode ('' = none; searchable, see search_cond); note_ts = time stamp of the synchronisation
  note TEXT NOT NULL DEFAULT '',
  note_ts INTEGER NOT NULL DEFAULT 0,
  -- Other versions of the media file from the feed (<podcast:alternateEnclosure>, JSON [{ url, type, len, bitrate, height, lang, title,
  -- codecs }], see alternates.rs); alt_choice = the version chosen by the user for this episode ('' = automatic, else its address);
  -- media_url = the address actually played and downloaded ('' = audio_url), worked out by alternates::apply. Kept per device.
  alternates TEXT NOT NULL DEFAULT '[]',
  alt_choice TEXT NOT NULL DEFAULT '',
  media_url TEXT NOT NULL DEFAULT '',
  -- Size of the file of <enclosure> in bytes as given by the feed (0 = unknown; for comparing it with the other versions)
  enc_len INTEGER NOT NULL DEFAULT 0,
  -- Soundbites from the feed (<podcast:soundbite>, JSON [{ start, dur, title }] in seconds, see feedparse::Soundbite; since 3.5.0)
  soundbites TEXT NOT NULL DEFAULT '[]',
  -- Place and license of the episode (<podcast:location>, <podcast:license>; JSON of feedparse::Place / License, '' = none) and the places
  -- to discuss it (<podcast:socialInteract>, JSON [feedparse::Social]); since 3.5.1
  place TEXT NOT NULL DEFAULT '',
  license TEXT NOT NULL DEFAULT '',
  social TEXT NOT NULL DEFAULT '[]',
  -- Own chapters of the user (JSON [[start in seconds, title]], '' = none; since 3.5.5, see mychapters.rs) - they take the place of a table
  -- of contents made from the transcript; my_ch_ts = time stamp of the synchronisation
  my_chapters TEXT NOT NULL DEFAULT '',
  my_ch_ts INTEGER NOT NULL DEFAULT 0,
  -- the episode's own cover in a large size (<podcast:images>, '' = none; since 3.5.6)
  image_big TEXT NOT NULL DEFAULT '',
  UNIQUE(show_id, guid)
);
-- Transcripts made on this device with Whisper (see whisper.rs) for episodes without a transcript in the feed: data = the transcript in
-- the form of extras::transcript (JSON), model = the Whisper model used, lang = the recognised language. Kept per device (not
-- synchronised: they can be large and can be made again); removed with their episode.
CREATE TABLE IF NOT EXISTS local_tr (
  episode_id INTEGER PRIMARY KEY,
  data TEXT NOT NULL,
  model TEXT NOT NULL DEFAULT '',
  lang TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL DEFAULT 0
);
-- Indexes for the list views (show, latest, downloaded, saved, in progress, history) - partial indexes (WHERE ...) stay small
CREATE INDEX IF NOT EXISTS idx_ep_show_date ON episodes(show_id, pub_date DESC);
CREATE INDEX IF NOT EXISTS idx_ep_date ON episodes(pub_date DESC);
CREATE INDEX IF NOT EXISTS idx_ep_dl ON episodes(dl_at DESC) WHERE dl_state IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_ep_saved ON episodes(saved_at DESC) WHERE saved = 1;
CREATE INDEX IF NOT EXISTS idx_ep_cont ON episodes(last_played DESC) WHERE position > 5 AND played = 0;
CREATE INDEX IF NOT EXISTS idx_ep_hist ON episodes(last_played DESC) WHERE last_played IS NOT NULL;
-- Last listening per podcast ('Recommendations': next episode, not heard in a while)
CREATE INDEX IF NOT EXISTS idx_ep_heard ON episodes(show_id, last_played) WHERE last_played IS NOT NULL;

-- Listening statistics: seconds listened per day and episode. Deliberately without a foreign key so that the statistics survive even if
-- a show is removed later.
CREATE TABLE IF NOT EXISTS listen_log(
  -- local day in the format YYYY-MM-DD
  day TEXT NOT NULL,
  episode_id INTEGER NOT NULL,
  show_id INTEGER NOT NULL,
  -- Show title at the time of listening (fallback if the show no longer exists)
  show_title TEXT,
  seconds REAL NOT NULL DEFAULT 0,
  PRIMARY KEY(day, episode_id)
);
CREATE INDEX IF NOT EXISTS idx_listen_show ON listen_log(show_id);

-- Podcasts the user does not want to be suggested any more. feed_url_norm = feed address in the normalised form of norm_url (feeds.rs).
CREATE TABLE IF NOT EXISTS discover_blocked(
  feed_url_norm TEXT PRIMARY KEY,
  title TEXT,
  blocked_at INTEGER NOT NULL
);

-- Queue 'Up next': ord defines the order (smallest value = next episode)
CREATE TABLE IF NOT EXISTS queue(
  ord INTEGER PRIMARY KEY,
  episode_id INTEGER NOT NULL UNIQUE REFERENCES episodes(id) ON DELETE CASCADE
);

-- Playlists: name and episodes in their order (ord). An episode is at most once in a playlist. uid = id of the playlist across devices.
-- rules = the rules of a smart playlist as JSON (it has no entries in playlist_items, see smartlist.rs); NULL = an ordinary playlist.
CREATE TABLE IF NOT EXISTS playlists(
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  uid TEXT,
  rules TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_pl_uid ON playlists(uid);
CREATE TABLE IF NOT EXISTS playlist_items(
  playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
  episode_id INTEGER NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
  ord INTEGER NOT NULL,
  PRIMARY KEY(playlist_id, episode_id)
);
CREATE INDEX IF NOT EXISTS idx_pl_items ON playlist_items(playlist_id, ord);
-- Deleted playlists (uid, time of deletion) - so that the synchronisation across devices deletes them on the other devices too
CREATE TABLE IF NOT EXISTS playlist_gone(
  uid TEXT PRIMARY KEY,
  ts INTEGER NOT NULL
);

-- Bookmarks (see bookmarks.rs): marked places in episodes with an optional note. uid = id of the bookmark across devices; ts = time of
-- the last change (the newest version wins in the synchronisation); deleted = 1 keeps a deleted bookmark as a marker for a while, so that
-- the deletion reaches the other devices (cleaned up after 90 days, see cleaner.rs)
CREATE TABLE IF NOT EXISTS bookmarks(
  id INTEGER PRIMARY KEY,
  uid TEXT NOT NULL UNIQUE,
  episode_id INTEGER NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
  at REAL NOT NULL,
  note TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  ts INTEGER NOT NULL,
  deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_bm_ep ON bookmarks(episode_id);
-- Reminders 'Listen later' (since 3.5.5, see reminders.rs): at the time `at` (ms) a notification offers the episode; one per episode. Kept
-- per device (synchronised reminders would ring on every device at once).
CREATE TABLE IF NOT EXISTS reminders(
  episode_id INTEGER PRIMARY KEY REFERENCES episodes(id) ON DELETE CASCADE,
  at INTEGER NOT NULL,
  created_at INTEGER NOT NULL
);

-- Login of private feeds (see auth.rs): user name and the password sealed in the key store of the system (secrets.rs) per podcast.
-- Not synchronised: every device asks for it itself.
CREATE TABLE IF NOT EXISTS feed_auth(
  show_id INTEGER PRIMARY KEY REFERENCES shows(id) ON DELETE CASCADE,
  user TEXT NOT NULL,
  secret TEXT NOT NULL
);

-- People of shows and episodes (Podcasting 2.0 <podcast:person>): hosts, guests, ... episode_id NULL = person of the whole show.
-- name_key = name in lower case without surrounding spaces (the same person in different podcasts is found by it).
CREATE TABLE IF NOT EXISTS people(
  id INTEGER PRIMARY KEY,
  show_id INTEGER NOT NULL REFERENCES shows(id) ON DELETE CASCADE,
  episode_id INTEGER REFERENCES episodes(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  name_key TEXT NOT NULL,
  role TEXT NOT NULL DEFAULT 'host',
  grp TEXT NOT NULL DEFAULT '',
  img TEXT,
  href TEXT
);
CREATE INDEX IF NOT EXISTS idx_people_key ON people(name_key);
CREATE INDEX IF NOT EXISTS idx_people_show ON people(show_id);
CREATE INDEX IF NOT EXISTS idx_people_ep ON people(episode_id) WHERE episode_id IS NOT NULL;

-- Live broadcasts of the shows from their feeds (<podcast:liveItem>, see feedparse.rs): replaced with every change of the feed.
-- status 'pending' (announced), 'live' or 'ended'; start_at/end_at in ms (0 = not given); url = the stream ('' = none yet),
-- link = page to follow it elsewhere. Not episodes: they are neither downloaded nor counted, and keep no playback position.
CREATE TABLE IF NOT EXISTS live_items(
  id INTEGER PRIMARY KEY,
  show_id INTEGER NOT NULL REFERENCES shows(id) ON DELETE CASCADE,
  guid TEXT NOT NULL,
  title TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL,
  start_at INTEGER NOT NULL DEFAULT 0,
  end_at INTEGER NOT NULL DEFAULT 0,
  url TEXT NOT NULL DEFAULT '',
  mime TEXT NOT NULL DEFAULT '',
  is_video INTEGER NOT NULL DEFAULT 0,
  link TEXT,
  image_url TEXT,
  snippet TEXT NOT NULL DEFAULT '',
  UNIQUE(show_id, guid)
);

-- Loaded chapter and transcript files, already read (see extras.rs): address -> JSON of the result, time of loading
CREATE TABLE IF NOT EXISTS ext_cache(
  url TEXT PRIMARY KEY,
  data TEXT NOT NULL,
  fetched_at INTEGER NOT NULL
);

-- Actions of the gpodder synchronisation (see gpodder.rs) for episodes that are not known here yet: tried again with the next rounds
CREATE TABLE IF NOT EXISTS gp_pending(
  id INTEGER PRIMARY KEY,
  data TEXT NOT NULL,
  at INTEGER NOT NULL
);

-- Values of the synchronisation (see sync.rs and gpodder.rs): 'queue_ts' = time of the last change of the queue, 'dirty' = time of the
-- last change of any synchronised value (the synchronisation writes its data after such a change), 'queue_playlist' = playlist the queue
-- was started from (0 = an own list), 'gp_*' = time stamps of the gpodder server
CREATE TABLE IF NOT EXISTS sync_meta(
  k TEXT PRIMARY KEY,
  v INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO sync_meta(k, v) VALUES('queue_ts', 0), ('dirty', 0), ('queue_playlist', 0);

-- Search index of the transcripts (see trindex.rs): one row per transcript section (text, episode, start in seconds or NULL).
-- Full-text index (FTS5) whose words are compared without case and accents ('Muller' finds 'Müller').
CREATE VIRTUAL TABLE IF NOT EXISTS tr_fts USING fts5(text, ep_id UNINDEXED, start UNINDEXED, tokenize = 'unicode61 remove_diacritics 2');
-- Episodes whose transcripts were put into the index (ok = 1) or could not be loaded (ok = 0, tried again after a week), with the time
CREATE TABLE IF NOT EXISTS tr_indexed(
  ep_id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  ok INTEGER NOT NULL
);
"#;

/// Current time in ms since 1970, in SQL (for the triggers below)
const NOW_MS: &str = "CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)";

/// Synchronised values and the columns of their time stamps: (table, column, time stamp column). The triggers set the time stamp whenever
/// a value really changes - wherever the change comes from. A change that sets the time stamp itself (a value taken over from another
/// device keeps that device's time stamp) is left alone by the triggers. Each trigger also notes the change in sync_meta('dirty').
const SYNC_FIELDS: [(&str, &str, &str); 11] = [
    ("episodes", "position", "pos_ts"),
    ("episodes", "my_chapters", "my_ch_ts"),
    ("episodes", "played", "played_ts"),
    ("episodes", "saved", "saved_ts"),
    ("episodes", "rating", "rating_ts"),
    ("episodes", "note", "note_ts"),
    ("shows", "subscribed", "sub_ts"),
    ("shows", "auto_download", "auto_ts"),
    ("shows", "notify", "notify_ts"),
    ("shows", "auto_queue", "aq_ts"),
    ("shows", "groups", "groups_ts"),
];

/// SQL of all triggers of the synchronisation: the time stamps of SYNC_FIELDS, every change of the queue (sets 'queue_ts') and of the
/// playlists (a deleted playlist is noted in playlist_gone so that the other devices delete it too).
fn sync_triggers() -> String {
    let mut s = String::new();
    for (table, col, ts) in SYNC_FIELDS {
        s += &format!(
            "CREATE TRIGGER IF NOT EXISTS sync_{table}_{col} AFTER UPDATE OF {col} ON {table}
  WHEN NEW.{col} IS NOT OLD.{col} AND NEW.{ts} IS OLD.{ts}
BEGIN
  UPDATE {table} SET {ts} = {NOW_MS} WHERE id = NEW.id;
  UPDATE sync_meta SET v = {NOW_MS} WHERE k = 'dirty';
END;
"
        );
    }
    // (cont_hide is its own time stamp: a change only marks the data as changed for the synchronisation)
    s += &format!(
        "CREATE TRIGGER IF NOT EXISTS sync_episodes_cont_hide AFTER UPDATE OF cont_hide ON episodes
  WHEN NEW.cont_hide IS NOT OLD.cont_hide
BEGIN
  UPDATE sync_meta SET v = {NOW_MS} WHERE k = 'dirty';
END;
"
    );
    for op in ["INSERT", "DELETE", "UPDATE"] {
        s += &format!(
            "CREATE TRIGGER IF NOT EXISTS sync_queue_{} AFTER {op} ON queue
BEGIN
  UPDATE sync_meta SET v = {NOW_MS} WHERE k IN ('queue_ts', 'dirty');
END;
",
            op.to_lowercase()
        );
    }
    s += &format!(
        "CREATE TRIGGER IF NOT EXISTS sync_playlists_insert AFTER INSERT ON playlists
BEGIN
  UPDATE sync_meta SET v = {NOW_MS} WHERE k = 'dirty';
END;
CREATE TRIGGER IF NOT EXISTS sync_playlists_update AFTER UPDATE ON playlists
BEGIN
  UPDATE sync_meta SET v = {NOW_MS} WHERE k = 'dirty';
END;
CREATE TRIGGER IF NOT EXISTS sync_playlists_delete AFTER DELETE ON playlists
BEGIN
  INSERT OR REPLACE INTO playlist_gone(uid, ts) SELECT OLD.uid, {NOW_MS} WHERE OLD.uid IS NOT NULL;
  UPDATE sync_meta SET v = {NOW_MS} WHERE k = 'dirty';
END;
"
    );
    s
}

/// Settings of every connection:
///   WAL journal + synchronous=NORMAL  -> fast writes, still safe on a crash; readers never block the writer
///   foreign_keys=ON                   -> episodes are deleted together with their show (ON DELETE CASCADE)
///   temp_store/cache_size             -> large lists stay smooth
///   busy_timeout                      -> connections wait for each other's short write transactions instead of failing
const PRAGMAS: &str = "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY; \
                       PRAGMA cache_size=-32000; PRAGMA busy_timeout=8000;";

/// Number of read-only connections (queries run on them in turn)
const READERS: usize = 3;

/// The open database: one connection for writing and a few for reading.
pub struct Db {
    writer: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    next: AtomicUsize,
}

/// Brings a database of an older version up to the current schema (columns added later; CREATE TABLE IF NOT EXISTS does not add them)
fn migrate(c: &Connection) -> Result<()> {
    let has = |table: &str, col: &str| -> Result<bool> {
        Ok(col_list(c, &format!("SELECT name FROM pragma_table_info('{table}')"))?.iter().any(|n| n == col))
    };
    // 3.0.1: 'Don't show again' in 'Continue listening'
    if !has("episodes", "cont_hide")? {
        c.execute_batch("ALTER TABLE episodes ADD COLUMN cont_hide INTEGER NOT NULL DEFAULT 0")?;
    }
    // 3.0.2: seasons and trailers (the feeds are read anew once, see PARSER_VERSION in feedparse.rs, which fills them)
    if !has("episodes", "season_name")? {
        c.execute_batch("ALTER TABLE episodes ADD COLUMN season_name TEXT")?;
    }
    if !has("episodes", "ep_type")? {
        c.execute_batch("ALTER TABLE episodes ADD COLUMN ep_type TEXT NOT NULL DEFAULT ''")?;
    }
    // 3.3.1: support links (the table live_items is created by the schema; the feeds are read anew once, see PARSER_VERSION)
    if !has("shows", "funding")? {
        c.execute_batch("ALTER TABLE shows ADD COLUMN funding TEXT NOT NULL DEFAULT '[]'")?;
    }
    // 3.3.2: podroll and the podcast's own guid (filled when the feeds are read anew, see PARSER_VERSION)
    if !has("shows", "podroll")? {
        c.execute_batch("ALTER TABLE shows ADD COLUMN pod_guid TEXT NOT NULL DEFAULT ''; ALTER TABLE shows ADD COLUMN podroll TEXT NOT NULL DEFAULT '[]'")?;
    }
    // 3.3.3: smart playlists
    if !has("playlists", "rules")? {
        c.execute_batch("ALTER TABLE playlists ADD COLUMN rules TEXT")?;
    }
    // 3.4.0: ratings of episodes, putting new episodes into 'Up next' by themselves
    if !has("episodes", "rating")? {
        c.execute_batch("ALTER TABLE episodes ADD COLUMN rating INTEGER NOT NULL DEFAULT 0; ALTER TABLE episodes ADD COLUMN rating_ts INTEGER NOT NULL DEFAULT 0")?;
    }
    if !has("shows", "auto_queue")? {
        c.execute_batch("ALTER TABLE shows ADD COLUMN auto_queue INTEGER NOT NULL DEFAULT 0; ALTER TABLE shows ADD COLUMN aq_ts INTEGER NOT NULL DEFAULT 0")?;
    }
    c.execute_batch("CREATE INDEX IF NOT EXISTS idx_ep_rating ON episodes(rating DESC, rating_ts DESC) WHERE rating > 0")?;
    // 3.4.1: groups of the podcasts, notes of the episodes
    if !has("shows", "groups")? {
        c.execute_batch("ALTER TABLE shows ADD COLUMN groups TEXT NOT NULL DEFAULT '[]'; ALTER TABLE shows ADD COLUMN groups_ts INTEGER NOT NULL DEFAULT 0")?;
    }
    if !has("episodes", "note")? {
        c.execute_batch("ALTER TABLE episodes ADD COLUMN note TEXT NOT NULL DEFAULT ''; ALTER TABLE episodes ADD COLUMN note_ts INTEGER NOT NULL DEFAULT 0")?;
    }
    // 3.4.2: other versions of the media file (the table local_tr comes from the schema above, CREATE TABLE IF NOT EXISTS)
    if !has("episodes", "alternates")? {
        c.execute_batch(
            "ALTER TABLE episodes ADD COLUMN alternates TEXT NOT NULL DEFAULT '[]'; ALTER TABLE episodes ADD COLUMN alt_choice TEXT NOT NULL DEFAULT '';
             ALTER TABLE episodes ADD COLUMN media_url TEXT NOT NULL DEFAULT ''; ALTER TABLE episodes ADD COLUMN enc_len INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    // 3.5.0: soundbites
    if !has("episodes", "soundbites")? {
        c.execute_batch("ALTER TABLE episodes ADD COLUMN soundbites TEXT NOT NULL DEFAULT '[]'")?;
    }
    // 3.5.1: place and license of podcasts and episodes, places to discuss episodes (filled when the feeds are read anew, see PARSER_VERSION)
    if !has("shows", "place")? {
        c.execute_batch("ALTER TABLE shows ADD COLUMN place TEXT NOT NULL DEFAULT ''; ALTER TABLE shows ADD COLUMN license TEXT NOT NULL DEFAULT ''")?;
    }
    if !has("episodes", "place")? {
        c.execute_batch(
            "ALTER TABLE episodes ADD COLUMN place TEXT NOT NULL DEFAULT ''; ALTER TABLE episodes ADD COLUMN license TEXT NOT NULL DEFAULT '';
             ALTER TABLE episodes ADD COLUMN social TEXT NOT NULL DEFAULT '[]'",
        )?;
    }
    // 3.5.5: own chapters (synchronised) and the release rhythm of the podcasts (the table of the reminders comes with the schema)
    if !has("episodes", "my_chapters")? {
        c.execute_batch("ALTER TABLE episodes ADD COLUMN my_chapters TEXT NOT NULL DEFAULT ''; ALTER TABLE episodes ADD COLUMN my_ch_ts INTEGER NOT NULL DEFAULT 0")?;
    }
    if !has("shows", "rhythm")? {
        c.execute_batch("ALTER TABLE shows ADD COLUMN rhythm TEXT NOT NULL DEFAULT ''")?;
    }
    // 3.5.6: the declared schedule and the large covers (filled when the feeds are read anew, see PARSER_VERSION)
    if !has("shows", "update_freq")? {
        c.execute_batch("ALTER TABLE shows ADD COLUMN update_freq TEXT NOT NULL DEFAULT ''; ALTER TABLE shows ADD COLUMN image_big TEXT NOT NULL DEFAULT ''")?;
    }
    if !has("episodes", "image_big")? {
        c.execute_batch("ALTER TABLE episodes ADD COLUMN image_big TEXT NOT NULL DEFAULT ''")?;
    }
    Ok(())
}

/// The first column of every row of a query as text
fn col_list(c: &Connection, sql: &str) -> Result<Vec<String>> {
    let mut st = c.prepare(sql)?;
    let v = st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(v)
}

impl Db {
    /// Opens (or creates) the database file, creates the schema and the triggers and opens the read-only connections.
    pub fn open(file: &Path) -> Result<Arc<Db>> {
        let w = Connection::open(file)?;
        w.execute_batch(PRAGMAS)?;
        w.execute_batch(SCHEMA)?;
        migrate(&w)?;
        w.execute_batch(&sync_triggers())?;
        let mut readers = Vec::new();
        for _ in 0..READERS {
            let r = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
            r.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA cache_size=-16000; PRAGMA busy_timeout=8000;")?;
            readers.push(Mutex::new(r));
        }
        Ok(Arc::new(Db { writer: Mutex::new(w), readers, next: AtomicUsize::new(0) }))
    }

    /// Replaces the whole content of the database by the database file `src` (restoring a backup, see backup.rs) with SQLite's backup
    /// function, while the program keeps running: the writing connection is locked meanwhile, the reading connections see the new content
    /// with their next query. Afterwards the content is brought up to the current schema (a backup of an older version).
    pub fn replace_with(&self, src: &Path) -> Result<()> {
        let mut c = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        c.restore(rusqlite::MAIN_DB, src, None::<fn(rusqlite::backup::Progress)>)?;
        c.execute_batch(PRAGMAS)?;
        c.execute_batch(SCHEMA)?;
        migrate(&c)?;
        c.execute_batch(&sync_triggers())?;
        Ok(())
    }

    /// Runs `f` with the writing connection, on the current thread (for short work; see [`Db::write`] for the async side).
    pub fn w<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let c = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        f(&c)
    }

    /// Runs `f` with one of the read-only connections, on the current thread.
    pub fn r<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let i = self.next.fetch_add(1, Ordering::Relaxed) % self.readers.len();
        let c = self.readers[i].lock().unwrap_or_else(|e| e.into_inner());
        f(&c)
    }

    /// Runs `f` with the writing connection on a blocking thread and waits for it without blocking the asynchronous runtime.
    pub async fn write<T: Send + 'static>(self: &Arc<Self>, f: impl FnOnce(&Connection) -> Result<T> + Send + 'static) -> Result<T> {
        let db = self.clone();
        tokio::task::spawn_blocking(move || db.w(f)).await?
    }

    /// Runs `f` with a read-only connection on a blocking thread (see [`Db::write`]).
    pub async fn read<T: Send + 'static>(self: &Arc<Self>, f: impl FnOnce(&Connection) -> Result<T> + Send + 'static) -> Result<T> {
        let db = self.clone();
        tokio::task::spawn_blocking(move || db.r(f)).await?
    }
}

/// Runs `f` in a transaction: COMMIT on success, ROLLBACK on error (the database stays unchanged) and the error is passed on.
/// All writes of a feed happen in one go - that is much faster than individual writes.
pub fn tx<T>(c: &Connection, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    c.execute_batch("BEGIN IMMEDIATE")?;
    match f(c) {
        Ok(v) => {
            c.execute_batch("COMMIT")?;
            Ok(v)
        }
        Err(e) => {
            let _ = c.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/* ---------- Rows as JSON ---------- */

/// One column value as JSON (integers stay integers, text stays text; binary data does not occur and becomes null)
fn cell(v: ValueRef) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(_) => Value::Null,
    }
}

/// All rows of a query as JSON objects { column: value }
pub fn rows<P: Params>(c: &Connection, sql: &str, p: P) -> Result<Vec<Value>> {
    let mut st = c.prepare_cached(sql)?;
    let names: Vec<String> = st.column_names().map(String::from).collect();
    let mut out = Vec::new();
    let mut rs = st.query(p)?;
    while let Some(r) = rs.next()? {
        let mut m = Map::with_capacity(names.len());
        for (i, n) in names.iter().enumerate() {
            m.insert(n.clone(), cell(r.get_ref(i)?));
        }
        out.push(Value::Object(m));
    }
    Ok(out)
}

/// The first row of a query as a JSON object, or None
pub fn row<P: Params>(c: &Connection, sql: &str, p: P) -> Result<Option<Value>> {
    Ok(rows(c, sql, p)?.into_iter().next())
}

/// The first column of the first row (None if there is no row or the value is NULL)
pub fn one<T: rusqlite::types::FromSql, P: Params>(c: &Connection, sql: &str, p: P) -> Result<Option<T>> {
    let mut st = c.prepare_cached(sql)?;
    let mut rs = st.query(p)?;
    match rs.next()? {
        Some(r) => Ok(r.get::<_, Option<T>>(0)?),
        None => Ok(None),
    }
}

/// The first column of all rows (NULL values are skipped)
pub fn col<T: rusqlite::types::FromSql, P: Params>(c: &Connection, sql: &str, p: P) -> Result<Vec<T>> {
    let mut st = c.prepare_cached(sql)?;
    let mut out = Vec::new();
    let mut rs = st.query(p)?;
    while let Some(r) = rs.next()? {
        if let Some(v) = r.get::<_, Option<T>>(0)? {
            out.push(v);
        }
    }
    Ok(out)
}

/// Executes a statement and returns the number of changed rows
pub fn exec<P: Params>(c: &Connection, sql: &str, p: P) -> Result<usize> {
    Ok(c.prepare_cached(sql)?.execute(p)?)
}

/// Value of sync_meta (0 if missing)
pub fn meta(c: &Connection, k: &str) -> Result<i64> {
    Ok(one::<i64, _>(c, "SELECT v FROM sync_meta WHERE k=?", [k])?.unwrap_or(0))
}

/// Sets a value of sync_meta
pub fn set_meta(c: &Connection, k: &str, v: i64) -> Result<()> {
    exec(c, "INSERT INTO sync_meta(k, v) VALUES(?, ?) ON CONFLICT(k) DO UPDATE SET v=excluded.v", rusqlite::params![k, v])?;
    Ok(())
}

/// Integer field of a JSON object (0 if missing)
pub fn i(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64))).unwrap_or(0)
}
/// Text field of a JSON object ('' if missing)
pub fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Categories of a show (the JSON array in the column 'cats') as a list
pub fn cats_of(cats: &str) -> Vec<String> {
    serde_json::from_str::<Vec<Value>>(cats)
        .map(|a| a.into_iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

/* ---------- Episode lists ---------- */

/// Columns that are enough for episode lists. Long texts (description) are deliberately NOT loaded - that keeps lists with thousands of
/// episodes fast.
pub const LIGHT: &str = "e.id, e.show_id, e.title, e.snippet, e.pub_date, e.duration, e.is_video, e.played, e.position,
  e.saved, e.rating, e.note <> '' AS has_note, e.dl_state, e.dl_keep, e.image_url, e.last_played, e.season, e.episode_no, e.season_name, e.ep_type, s.title AS show_title,
  s.image_url AS show_image";

/// Sort orders of the 'downloads' view (the value of sc.sort selects one; the keys are the ones used by the UI)
fn dl_sort(k: &str) -> &'static str {
    match k {
        "dlAsc" => "e.dl_at ASC",
        "titleAsc" => "e.title COLLATE NOCASE ASC",
        "titleDesc" => "e.title COLLATE NOCASE DESC",
        "pubAsc" => "e.pub_date ASC",
        "pubDesc" => "e.pub_date DESC",
        _ => "e.dl_at DESC",
    }
}

/// Longest note of an episode (characters)
pub const NOTE_MAX: usize = 5000;
/// A note of an episode as stored: without spaces at the ends, at most NOTE_MAX characters
pub fn clean_note(n: &str) -> String {
    n.trim().chars().take(NOTE_MAX).collect()
}

/// Is the search field `k` chosen? fields = { name, eps, desc } (missing = all three)
fn field_on(fields: &Value, k: &str) -> bool {
    fields.get(k).and_then(Value::as_bool) != Some(false)
}

/// The search text prepared for LIKE: the special characters \ % _ are escaped so that they are searched literally
pub(crate) fn like(q: &str) -> String {
    let mut s = String::from("%");
    for ch in q.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            s.push('\\');
        }
        s.push(ch);
    }
    s.push('%');
    s
}

/// Search condition for the text `q` in the fields chosen by the user. fields = { name, eps, desc, tr, notes } (missing = all):
///   name = podcast name (show title), eps = episode title, desc = podcast description (show description and the start of the episode
///   description, the 'snippet' - the full episode descriptions are deliberately not searched because that would be slow in large libraries),
///   tr = the transcripts in the search index (all words, as starts of words - see trindex.rs), notes = the own notes of the episode and
///   of its bookmarks (since 3.4.1).
/// Returns (sql, parameters) or None if there is no search text. If no field is chosen, nothing can match ('0').
pub fn search_cond(q: &str, fields: &Value) -> Option<(String, Vec<SqlValue>)> {
    let q = q.trim();
    if q.is_empty() {
        return None;
    }
    let l = like(q);
    let mut parts = Vec::new();
    if field_on(fields, "name") {
        parts.push("s.title LIKE ? ESCAPE '\\'");
    }
    if field_on(fields, "eps") {
        parts.push("e.title LIKE ? ESCAPE '\\'");
    }
    if field_on(fields, "desc") {
        parts.push("s.description LIKE ? ESCAPE '\\'");
        parts.push("e.snippet LIKE ? ESCAPE '\\'");
    }
    if field_on(fields, "notes") {
        parts.push("e.note LIKE ? ESCAPE '\\'");
        parts.push("e.id IN (SELECT episode_id FROM bookmarks WHERE deleted = 0 AND note LIKE ? ESCAPE '\\')");
    }
    let mut params: Vec<SqlValue> = parts.iter().map(|_| SqlValue::Text(l.clone())).collect();
    // the transcripts (search index, see trindex.rs)
    if field_on(fields, "tr")
        && let Some(fq) = crate::trindex::fts_query(q)
    {
        parts.push("e.id IN (SELECT ep_id FROM tr_fts WHERE tr_fts MATCH ?)");
        params.push(SqlValue::Text(fq));
    }
    if parts.is_empty() {
        return Some(("0".into(), vec![]));
    }
    Some((format!("({})", parts.join(" OR ")), params))
}

/// SQL parts of a view (see [`scope`])
struct Scope {
    from: String,
    where_: String,
    params: Vec<SqlValue>,
    order: String,
}

/// Translates the description of a view into SQL parts. sc.kind selects the view:
///   show        all episodes of a show (sc.showId); with sc.season only that season, in the order of the episode numbers
///   latest      newest episodes of all subscriptions, published at sc.since or later (the period chosen in the settings; 0 = all)
///   downloads   running/waiting downloads first, then the downloaded episodes in the order sc.sort (default: most recently downloaded first)
///   saved       saved episodes
///   queue       the queue in its order
///   playlist    the episodes of a playlist in their order (sc.playlistId); a smart playlist becomes 'smart' (see smartlist::resolve)
///   smart       the episodes of the rule set sc.rules in its order (see smartlist.rs)
///   rated       'Favorites': the rated episodes, best first (most recently rated first among the same rating); sc.minRating = at least
///               this many stars
///   history     the episodes heard, most recently heard first (heard after sc.after, the time the history was cleared; without the ones
///               the user removed from it, see hist_hide). Playbacks on other devices count too: the synchronisation sets last_played.
///   person      episodes in which a person appears (sc.person = name_key, see the table people)
///   transcripts episodes whose transcript contains the search text sc.q (search index, see trindex.rs)
/// sc.q / sc.fields: optional search text and the fields it is searched in (see search_cond).
/// sc.showIds / sc.langs / sc.cats / sc.played: optional filters (lists of podcast ids, language codes, category names, and 'played' /
/// 'unplayed').
fn scope(sc: &Value) -> Scope {
    let mut from = "FROM episodes e JOIN shows s ON s.id = e.show_id".to_string();
    let mut wh: Vec<String> = Vec::new();
    let mut params: Vec<SqlValue> = Vec::new();
    let mut order = "e.pub_date DESC, e.id DESC".to_string();
    match s(sc, "kind") {
        "show" => {
            wh.push("e.show_id = ?".into());
            params.push(SqlValue::Integer(i(sc, "showId")));
            // (a local podcast in the order of its files, see local.rs)
            order = "(CASE WHEN s.feed_url LIKE 'local:%' THEN e.episode_no ELSE 0 END), e.pub_date DESC, e.id DESC".into();
            // one season (sc.season): in the order of the episode numbers, from the first episode on
            if let Some(n) = sc.get("season").and_then(Value::as_i64) {
                wh.push("e.season = ?".into());
                params.push(SqlValue::Integer(n));
                order = "(e.episode_no IS NULL), e.episode_no, e.pub_date, e.id".into();
            }
        }
        "latest" => {
            wh.push("s.subscribed = 1".into());
            // (the files of local podcasts are no new episodes)
            wh.push("s.feed_url NOT LIKE 'local:%'".into());
            let since = i(sc, "since");
            if since > 0 {
                wh.push("e.pub_date >= ?".into());
                params.push(SqlValue::Integer(since));
            }
        }
        "downloads" => {
            wh.push("e.dl_state IS NOT NULL".into());
            order = format!("(e.dl_state = 'done'), {}, e.id", dl_sort(s(sc, "sort")));
        }
        "saved" => {
            wh.push("e.saved = 1".into());
            order = "e.saved_at DESC".into();
        }
        "rated" => {
            wh.push("e.rating >= ?".into());
            params.push(SqlValue::Integer(i(sc, "minRating").clamp(1, 5)));
            order = "e.rating DESC, e.rating_ts DESC, e.id DESC".into();
        }
        "history" => {
            wh.push("e.last_played IS NOT NULL".into());
            wh.push("e.last_played > e.hist_hide".into());
            wh.push("e.last_played > ?".into());
            params.push(SqlValue::Integer(i(sc, "after")));
            order = "e.last_played DESC, e.id DESC".into();
        }
        "person" => {
            wh.push("e.id IN (SELECT episode_id FROM people WHERE name_key = ? AND episode_id IS NOT NULL)".into());
            params.push(SqlValue::Text(s(sc, "person").to_string()));
        }
        // Transcript search over all episodes in the index (the search text sc.q only searches the transcripts here)
        "transcripts" => match crate::trindex::fts_query(s(sc, "q")) {
            Some(fq) => {
                wh.push("e.id IN (SELECT ep_id FROM tr_fts WHERE tr_fts MATCH ?)".into());
                params.push(SqlValue::Text(fq));
            }
            None => wh.push("0".into()),
        },
        // (the queue drives the query - CROSS JOIN fixes the order; otherwise SQLite may scan all episodes and look each one up in the
        // queue, which with a search text is very slow in large libraries)
        "queue" => {
            from = "FROM queue q CROSS JOIN episodes e ON e.id = q.episode_id JOIN shows s ON s.id = e.show_id".into();
            order = "q.ord".into();
        }
        "playlist" => {
            from = "FROM playlist_items pi CROSS JOIN episodes e ON e.id = pi.episode_id JOIN shows s ON s.id = e.show_id".into();
            wh.push("pi.playlist_id = ?".into());
            params.push(SqlValue::Integer(i(sc, "playlistId")));
            order = "pi.ord".into();
        }
        // (the rule set picks the episodes - with its limit - in a sub-query; the outer query keeps its order and adds the search)
        "smart" => {
            let (w, p, o, limit) = crate::smartlist::cond(&sc["rules"]);
            wh.push(format!("e.id IN (SELECT e.id FROM episodes e JOIN shows s ON s.id = e.show_id WHERE {w} ORDER BY {o} LIMIT {limit})"));
            params.extend(p);
            order = o;
        }
        _ => wh.push("0".into()),
    }
    // Optional filters (used by the 'Downloads' view)
    let list = |k: &str| -> Vec<Value> { sc.get(k).and_then(Value::as_array).map(|a| a.iter().take(500).cloned().collect()).unwrap_or_default() };
    let pl: Vec<String> = list("played").iter().filter_map(|v| v.as_str().map(String::from)).collect();
    let (has_p, has_u) = (pl.iter().any(|x| x == "played"), pl.iter().any(|x| x == "unplayed"));
    if has_p != has_u {
        wh.push(if has_p { "e.played = 1" } else { "e.played = 0" }.into());
    }
    let ids: Vec<i64> = list("showIds").iter().filter_map(Value::as_i64).collect();
    if !ids.is_empty() {
        wh.push(format!("e.show_id IN ({})", vec!["?"; ids.len()].join(",")));
        params.extend(ids.into_iter().map(SqlValue::Integer));
    }
    let langs: Vec<String> = list("langs").iter().map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).collect();
    if !langs.is_empty() {
        wh.push(format!("s.language IN ({})", vec!["?"; langs.len()].join(",")));
        params.extend(langs.into_iter().map(SqlValue::Text));
    }
    // (groups of the podcast, see groups.rs)
    let groups: Vec<String> = list("groups").iter().filter_map(|v| v.as_str().map(String::from)).collect();
    if !groups.is_empty() {
        wh.push(format!("EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(s.groups) THEN s.groups ELSE '[]' END) WHERE value IN ({}))", vec!["?"; groups.len()].join(",")));
        params.extend(groups.into_iter().map(SqlValue::Text));
    }
    let cats: Vec<String> = list("cats").iter().map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).collect();
    if !cats.is_empty() {
        wh.push(format!("EXISTS (SELECT 1 FROM json_each(s.cats) WHERE value IN ({}))", vec!["?"; cats.len()].join(",")));
        params.extend(cats.into_iter().map(SqlValue::Text));
    }
    if s(sc, "kind") != "transcripts"
        && let Some((sql, p)) = search_cond(s(sc, "q"), sc.get("fields").unwrap_or(&Value::Null))
    {
        wh.push(sql);
        params.extend(p);
    }
    let where_ = if wh.is_empty() { String::new() } else { format!("WHERE {}", wh.join(" AND ")) };
    Scope { from, where_, params, order }
}

/// Number of entries of a view
pub fn count(c: &Connection, sc: &Value) -> Result<i64> {
    let smart = crate::smartlist::resolve(c, sc)?;
    let s = scope(smart.as_ref().unwrap_or(sc));
    let sql = format!("SELECT COUNT(*) {} {}", s.from, s.where_);
    Ok(one::<i64, _>(c, &sql, rusqlite::params_from_iter(s.params))?.unwrap_or(0))
}

/// One section (offset/limit) of a view - the UI only loads the currently visible pages on demand (virtual list). While the transcripts
/// are searched, every episode also gets its best hit in the transcript (column tr_hit, see trindex::HIT_SQL).
pub fn range(c: &Connection, sc: &Value, offset: i64, limit: i64) -> Result<Vec<Value>> {
    let smart = crate::smartlist::resolve(c, sc)?;
    let sc = smart.as_ref().unwrap_or(sc);
    let sco = scope(sc);
    let hit = crate::trindex::fts_query(s(sc, "q"))
        .filter(|_| s(sc, "kind") == "transcripts" || field_on(sc.get("fields").unwrap_or(&Value::Null), "tr"));
    let hit_col = if hit.is_some() { format!(", {}", crate::trindex::HIT_SQL) } else { String::new() };
    let sql = format!("SELECT {LIGHT}{hit_col} {} {} ORDER BY {} LIMIT ? OFFSET ?", sco.from, sco.where_, sco.order);
    let mut p: Vec<SqlValue> = hit.into_iter().map(SqlValue::Text).collect();
    p.extend(sco.params);
    p.push(SqlValue::Integer(limit.max(0)));
    p.push(SqlValue::Integer(offset.max(0)));
    rows(c, &sql, rusqlite::params_from_iter(p))
}

/// Search in the subscribed shows ('Shows' view): ids of the shows that contain the text q in the fields chosen by the user
/// (fields = { name, eps, desc }, missing = all three): name = show title, eps = the title of one of its episodes, desc = the show
/// description or the start of one of its episode descriptions (the same fields as search_cond). The episodes are searched in one pass.
pub fn search_shows(c: &Connection, q: &str, fields: &Value) -> Result<Vec<i64>> {
    let q = q.trim();
    if q.is_empty() {
        return Ok(vec![]);
    }
    let l = like(q);
    let mut ids: Vec<i64> = Vec::new();
    let mut show_conds = Vec::new();
    if field_on(fields, "name") {
        show_conds.push("title LIKE ? ESCAPE '\\'");
    }
    if field_on(fields, "desc") {
        show_conds.push("description LIKE ? ESCAPE '\\'");
    }
    if !show_conds.is_empty() {
        let sql = format!("SELECT id FROM shows WHERE subscribed = 1 AND ({})", show_conds.join(" OR "));
        ids.extend(col::<i64, _>(c, &sql, rusqlite::params_from_iter(show_conds.iter().map(|_| l.clone())))?);
    }
    let mut ep_conds = Vec::new();
    if field_on(fields, "eps") {
        ep_conds.push("e.title LIKE ? ESCAPE '\\'");
    }
    if field_on(fields, "desc") {
        ep_conds.push("e.snippet LIKE ? ESCAPE '\\'");
    }
    let mut ep_params: Vec<SqlValue> = ep_conds.iter().map(|_| SqlValue::Text(l.clone())).collect();
    if field_on(fields, "tr")
        && let Some(fq) = crate::trindex::fts_query(q)
    {
        ep_conds.push("e.id IN (SELECT ep_id FROM tr_fts WHERE tr_fts MATCH ?)");
        ep_params.push(SqlValue::Text(fq));
    }
    if !ep_conds.is_empty() {
        let sql = format!(
            "SELECT DISTINCT e.show_id FROM episodes e JOIN shows s ON s.id = e.show_id WHERE s.subscribed = 1 AND ({})",
            ep_conds.join(" OR ")
        );
        for id in col::<i64, _>(c, &sql, rusqlite::params_from_iter(ep_params))? {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids.dedup();
    Ok(ids)
}
