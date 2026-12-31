// AUTEVICO Mediaverse Podcasts - bridge between the user interface and the program core (Rust, see src-tauri/src/commands.rs).
//
// The UI (app.js) only talks to window.podcasts. Every function there sends a request with the name of its channel (for example
// 'shows:list') and its arguments to the one command 'call' of the core and returns a promise with the answer. The core answers an
// unknown channel with an error. Events of the core (new data, download progress, ...) arrive through on(channel, callback).
//
// Before this script runs, the core injects window.__PODCASTS__ (see create_window in lib.rs):
//   platform  the operating system ('darwin', 'win32', 'linux')
//   art       base address of the cover protocol (podcasts-art://localhost/ or http://podcasts-art.localhost/ on Windows)
//   media     base address of the local media server for downloaded episodes (http://127.0.0.1:<port>/<secret>/)
//   version   version of the program
'use strict';
(() => {
  const T = window.__TAURI__;
  const env = window.__PODCASTS__ || { platform: 'linux', art: 'podcasts-art://localhost/', media: '', version: '' };
  // Creates a function that calls the channel 'ch' of the core with any arguments
  const inv = (ch) => (...args) => T.core.invoke('call', { ch, args: args.map((a) => (a === undefined ? null : a)) });
  // Events the UI may receive (all others are ignored)
  const EVENTS = new Set(['data:changed', 'dl:state', 'dl:progress', 'refresh:state', 'opml:progress', 'menu:cmd', 'notify:new', 'notify:live', 'sync:status',
    'sync:applied', 'settings:changed', 'update:state', 'gp:status', 'wp:status',
    // Chromecast (see cast.rs) and the buttons of the Android notification, lock screen, widget and Android Auto (see mobile.rs)
    'cast:devices', 'cast:status', 'media:remote',
    // transcripts made on this device (see whisper.rs)
    'tr:job', 'tr:model',
    // reminders 'Listen later' that are due (see reminders.rs, since 3.5.5)
    'reminder:due']);

  window.podcasts = {
    platform: env.platform,
    version: env.version,
    // Address of a cover: the core loads the image once, scales it down and keeps it in its cover cache (see media.rs)
    art: (url) => (url ? `${env.art}?u=${encodeURIComponent(url)}` : ''),
    // Address of a downloaded episode on the local media server of the core (with seeking, see media.rs)
    mediaUrl: (id) => env.media + id,
    // Address of an episode streamed through the local media server (private feeds with a login, sound processing; see media.rs)
    streamUrl: (id) => env.media + 's/' + id,
    // Address of a live stream (<podcast:liveItem>) through the local media server (private feeds, sound processing; see media.rs)
    liveUrl: (id) => env.media + 'l/' + id,
    // own clips of an episode saved as audio files (since 3.5.2, see clips.rs)
    clips: { export: inv('clips:export') },
    // notes and bookmarks as Markdown (since 3.5.4, see notesexport.rs): (id, 'ep' | 'show' | 'all', heading)
    notes: { export: inv('notes:export'), markdown: inv('notes:markdown'), saveQuote: inv('quote:saveImage') },
    // (since 3.5.5) own chapters: set(id, [[start, title]]) and the export as a chapter file of Podcasting 2.0
    chapters: { set: inv('chapters:set'), export: inv('chapters:export') },
    // import from other podcast apps (since 3.5.2, see appimport.rs)
    // local audio files and audio books (since 3.5.3, desktop)
    local: { addFolder: inv('local:addFolder'), next: inv('local:next'), open: inv('local:open') },
    appImport: { read: inv('appimport:read'), readApple: inv('appimport:readApple'), hasApple: inv('appimport:hasApple'), run: inv('appimport:run'), cancel: inv('appimport:cancel') },
    shows: {
      list: inv('shows:list'), get: inv('shows:get'), preview: inv('shows:preview'), subscribe: inv('shows:subscribe'),
      subscribeId: inv('shows:subscribeId'), unsubscribe: inv('shows:unsubscribe'), setAuto: inv('shows:setAuto'), setAutoQueue: inv('shows:setAutoQueue'),
      refresh: inv('shows:refresh'), latestEp: inv('shows:latestEp'), info: inv('shows:info'), update: inv('shows:update'),
      resetInfo: inv('shows:resetInfo'), markAllPlayed: inv('shows:markAllPlayed'), search: inv('shows:search'),
      seasons: inv('shows:seasons'), rhythm: inv('shows:rhythm'),
      // podcasts and episodes of the subscriptions at a place (since 3.5.1)
      byPlace: inv('shows:byPlace'),
    },
    // Login of private feeds (see auth.rs): ids of the shows with a login; set (show, user, password) - an empty user removes it
    auth: { shows: inv('auth:shows'), set: inv('auth:set') },
    // Backup and restore (see backup.rs)
    backup: {
      save: inv('backup:save'), pick: inv('backup:pick'), open: inv('backup:open'), restore: inv('backup:restore'), cancel: inv('backup:cancel'),
      list: inv('backup:list'), now: inv('backup:now'), openFolder: inv('backup:openFolder'),
    },
    // Bookmarks with notes (see bookmarks.rs)
    bookmarks: {
      add: inv('bookmarks:add'), list: inv('bookmarks:list'), ofEp: inv('bookmarks:ofEp'), count: inv('bookmarks:count'), note: inv('bookmarks:note'),
      remove: inv('bookmarks:remove'),
    },
    search: { query: inv('search:query'), top: inv('search:top') },
    eps: {
      count: inv('eps:count'), range: inv('eps:range'), get: inv('eps:get'), progress: inv('eps:progress'), setPlayed: inv('eps:setPlayed'),
      setSaved: inv('eps:setSaved'), setRating: inv('eps:setRating'), setNote: inv('eps:setNote'), alternates: inv('eps:alternates'), setAlt: inv('eps:setAlt'), ratedShows: inv('eps:ratedShows'), setKeep: inv('eps:setKeep'), extras: inv('eps:extras'), chapters: inv('eps:chapters'),
      comments: inv('eps:comments'),
      transcript: inv('eps:transcript'), trIndex: inv('trindex:status'),
    },
    // (elsewhere: the episodes with a person in all podcasts - Podcast Index, since 3.5.5)
    people: { show: inv('people:show'), get: inv('people:get'), elsewhere: inv('people:elsewhere') },
    // Reminders 'Listen later' (since 3.5.5, see reminders.rs); notify = the notification with a 'Play' button (Android, else false)
    remind: { set: inv('remind:set'), clear: inv('remind:clear'), list: inv('remind:list'), notify: inv('remind:notify') },
    // Quick actions of the app icon and Siri suggestions (since 3.5.5, Android/iOS, see shortcuts.rs)
    shortcuts: inv('app:shortcuts'), shortcutTake: inv('app:shortcutTake'), donate: inv('app:donate'),
    // Picture in picture on Android (since 3.5.5): the whole window becomes small (see MediaPlugin.kt); w/h = aspect ratio
    pip: inv('media:pip'),
    // Live broadcasts (<podcast:liveItem>): of a show, and the running ones of the subscribed shows
    live: { show: inv('live:show'), now: inv('live:now') },
    podroll: { show: inv('podroll:show'), home: inv('podroll:home') },
    // Podping: state of the connection (since 3.5.4, see podping.rs)
    podping: { status: inv('podping:status') },
    update: { state: inv('update:state'), check: inv('update:check'), install: inv('update:install') },
    queue: {
      ids: inv('queue:ids'), add: inv('queue:add'), remove: inv('queue:remove'), clear: inv('queue:clear'), pop: inv('queue:pop'),
      move: inv('queue:move'), source: inv('queue:source'), saveAs: inv('queue:saveAs'),
      // what is left to hear, and the listening time planner (since 3.5.2)
      remaining: inv('queue:remaining'), plan: inv('queue:plan'),
    },
    // groups of the podcasts (since 3.4.1, see groups.rs)
    // Transcripts made on this device with Whisper (desktop only, see whisper.rs)
    tr: { status: inv('tr:status'), getModel: inv('tr:getModel'), cancelModel: inv('tr:cancelModel'), deleteModel: inv('tr:deleteModel'),
      start: inv('tr:start'), cancel: inv('tr:cancel'), delete: inv('tr:delete') },
    groups: { list: inv('groups:list'), set: inv('groups:set'), rename: inv('groups:rename'), delete: inv('groups:delete') },
    playlists: {
      list: inv('playlists:list'), get: inv('playlists:get'), create: inv('playlists:create'), rename: inv('playlists:rename'),
      delete: inv('playlists:delete'), add: inv('playlists:add'), remove: inv('playlists:remove'), move: inv('playlists:move'),
      createSmart: inv('playlists:createSmart'), setRules: inv('playlists:setRules'), preview: inv('playlists:preview'),
      play: inv('playlists:play'),
      // sharing (since 3.5.0, see playlistshare.rs): save as 'podlist' or 'm3u'; make a playlist of a podcast list
      export: inv('playlists:export'), import: inv('playlists:import'),
    },
    dl: {
      start: inv('dl:start'), cancel: inv('dl:cancel'), remove: inv('dl:remove'), active: inv('dl:active'), openFolder: inv('dl:openFolder'),
      shows: inv('dl:shows'), playedCounts: inv('dl:playedCounts'), afterPlayed: inv('dl:afterPlayed'), usage: inv('dl:usage'), rules: inv('dl:rules'),
    },
    opml: { pick: inv('opml:pick'), analyze: inv('opml:analyze'), retry: inv('opml:retry'), cancel: inv('opml:cancel'), run: inv('opml:run'), export: inv('opml:export') },
    discover: { block: inv('discover:block'), blockedCount: inv('discover:blockedCount'), unblockAll: inv('discover:unblockAll') },
    stats: { add: inv('stats:add'), get: inv('stats:get'), review: inv('stats:review'), reset: inv('stats:reset') },
    history: { remove: inv('history:remove'), clear: inv('history:clear') },
    setTitle: inv('title:set'),
    setMenu: inv('menu:labels'),
    // The mini player on/off: the window becomes small and stays in front (since 3.5.0; returns whether it is on now)
    setMini: inv('app:mini'),
    feed: { saveDebug: inv('feed:saveDebug') },
    setPlaying: inv('app:playing'),
    // Chromecast: search, connect, commands (load/play/pause/seek/rate/stop), running session
    cast: { discover: inv('cast:discover'), connect: inv('cast:connect'), cmd: inv('cast:cmd'), active: inv('cast:active') },
    // Player state for the native Android part (notification, lock screen, widget, Android Auto); does nothing on the desktop
    mediaState: inv('media:state'),
    // Shake detection while the sleep timer runs (Android; does nothing on the desktop)
    shake: inv('media:shake'),
    home: { sections: inv('home:sections'), external: inv('home:external'), hideCont: inv('home:hideCont') },
    showWindow: inv('app:show'),
    startupTimes: inv('app:startup'),
    perf: inv('app:perf'),
    // System notification (title, text); the answer is false if notifications are not available
    notify: inv('app:notify'),
    settings: { get: inv('settings:get'), set: inv('settings:set'), pickDir: inv('settings:pickDir') },
    gpodder: { set: inv('gp:set'), now: inv('gp:now'), status: inv('gp:status') },
    wordpress: { connect: inv('wp:connect'), repass: inv('wp:repass'), off: inv('wp:off'), now: inv('wp:now'), status: inv('wp:status') },
    sync: { candidates: inv('sync:candidates'), choose: inv('sync:choose'), off: inv('sync:off'), now: inv('sync:now'), status: inv('sync:status'), settings: inv('sync:settings') },
    openExternal: inv('open:external'),
    // Receives the events of the core on one channel. Returns a function that ends the subscription (it also works if the
    // subscription is still being set up).
    on(channel, cb) {
      if (!EVENTS.has(channel)) return () => {};
      let off = null, gone = false;
      T.event.listen(channel, (e) => { if (!gone) cb(e.payload); }).then((u) => { if (gone) u(); else off = u; });
      return () => { gone = true; if (off) off(); };
    },
  };
})();
