// End-to-end test of AUTEVICO Mediaverse Podcasts: starts the real program (debug build) through tauri-driver and WebDriver, and checks
// the main paths through the interface of the UI (window.podcasts) and the visible page:
//   1. start: UI loaded, version, window title, start view
//   2. subscribe to two feeds of a local test server; the 'Shows' view lists them; the episodes are in the database
//   3. covers through the cover protocol (podcasts-art) are loaded and scaled down
//   4. download of an episode; playback of the downloaded file through the local media server (with seeking); playback position
//   5. queue and playlists; OPML text of the subscriptions; 'Continue Listening' (hide, comes back when heard again, card menu);
//      resetting the statistics through the button of the settings; texts of the languages pl, cs, sk, cy (plural forms)
//   5c. seasons and trailer of a feed; a faulty transcript (no header, no blank lines, times without fraction, served as text) is
//       repaired and lands in the transcript search; the Transcripts view, the cast button and the device search answer
//   5d. private feeds with a login (401 -> AUTH_REQUIRED / AUTH_FAILED, subscribing with the login, the login fields of the 'Add feed'
//       window, download and streaming through the media server with the login); bookmarks (key B, with a note, view, marks on the
//       progress slider); sound processing (the AudioContext, streaming through the media server with CORS); fade of the sleep timer
//   5h. backup and restore: a backup file without passwords and sync settings; changes afterwards are undone by the restore, the
//       settings and logins of this device stay, the downloaded file is found again, the UI loads anew
//   6. synchronisation through a folder: device A writes its sync file when it quits, device B (own data folder) takes over the
//      subscriptions, the playback position and the bookmarks
//
// Requirements (Linux): a debug build (cargo build in src-tauri), tauri-driver (cargo install tauri-driver), WebKitWebDriver (package
// webkit2gtk-driver) and a display (xvfb-run on a server). Run with: npm run e2e
import { Builder, Key } from 'selenium-webdriver';
import { spawn, execFileSync } from 'node:child_process';
import http from 'node:http';
import crypto from 'node:crypto';
import fs from 'node:fs';
import zlib from 'node:zlib';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const exe = path.join(root, 'src-tauri', 'target', 'debug', process.platform === 'win32' ? 'mediaverse-podcasts.exe' : 'mediaverse-podcasts');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'podcasts-e2e-'));
// (the sync folder as the program stores it after the choice in the settings: the sub folder 'Mediaverse Podcasts Sync' of the chosen one)
const syncDir = path.join(tmp, 'sync', 'Mediaverse Podcasts Sync');
fs.mkdirSync(syncDir, { recursive: true });
// (file dialogs: the program reads the path to open from pick.txt in this folder and saves files into it - see platform.rs)
const dialogs = path.join(tmp, 'dialogs');
fs.mkdirSync(dialogs, { recursive: true });

/* ---------- local test server: feeds, covers, audio ---------- */
// A short WAV file (2 seconds, 8 kHz, a quiet tone) - playable by every WebView without extra codecs
function wav(seconds = 2, rate = 8000) {
  const n = seconds * rate, b = Buffer.alloc(44 + n * 2);
  b.write('RIFF', 0); b.writeUInt32LE(36 + n * 2, 4); b.write('WAVEfmt ', 8); b.writeUInt32LE(16, 16); b.writeUInt16LE(1, 20); b.writeUInt16LE(1, 22);
  b.writeUInt32LE(rate, 24); b.writeUInt32LE(rate * 2, 28); b.writeUInt16LE(2, 32); b.writeUInt16LE(16, 34); b.write('data', 36); b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(Math.sin(i / 8) * 2000), 44 + i * 2);
  return b;
}
const AUDIO = wav();
const COVER = fs.readFileSync(path.join(root, 'src-tauri', 'icons', '128x128@2x.png'));
let port = 0;
// Feed 20: episodes with known lengths (15, 10, 20 and 5 minutes) for the listening time planner and the import from other apps (3.5.2)
const feed20 = () => `<?xml version="1.0" encoding="UTF-8"?><rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel>
<title>Plan podcast</title><description>Feed 20 of the test</description>
${[900, 600, 1200, 300].map((d, k) => `<item><title>Plan ${k + 1}</title><guid>t20-e${k + 1}</guid><pubDate>${new Date(Date.now() - (k + 1) * 864e5).toUTCString()}</pubDate>
<enclosure url="http://127.0.0.1:${port}/a/20-${k + 1}.wav" type="audio/wav" length="${AUDIO.length}"/><itunes:duration>${d}</itunes:duration></item>`).join('\n')}</channel></rss>`;
// Feed 22: one episode of 15 minutes without chapters but with a JSON transcript of three topics, for the table of contents (3.5.3)
const TOC_TOPICS = [['Garden', 'tomatoes', 'seeds', 'compost', 'watering'], ['Bitcoin', 'inflation', 'banks', 'interest', 'markets'],
  ['Football', 'goalkeeper', 'penalty', 'league', 'stadium']];
const TOC_JSON = JSON.stringify({ version: '1.0.0', segments: TOC_TOPICS.flatMap((t, k) => Array.from({ length: 60 }, (_, i) => ({
  startTime: (k * 60 + i) * 5, endTime: (k * 60 + i) * 5 + 5, speaker: 'Host',
  body: `and then we said that ${t[i % 5]} is really about ${t[(i * 3 + 1) % 5]} and also ${i % 7 ? 'something' : TOC_TOPICS[(k + 1) % 3][i % 5]} you know` }))) });
const feed22 = () => `<?xml version="1.0" encoding="UTF-8"?><rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel>
<title>Toc podcast</title><description>Feed 22 of the test</description>
<item><title>Toc 1</title><guid>t22-e1</guid><pubDate>${new Date(Date.now() - 864e5).toUTCString()}</pubDate>
<enclosure url="http://127.0.0.1:${port}/a/22-1.wav" type="audio/wav" length="${AUDIO.length}"/><itunes:duration>900</itunes:duration>
<podcast:transcript url="http://127.0.0.1:${port}/t/22.json" type="application/json"/></item></channel></rss>`;
// Feed 23 (since 3.5.5): a podcast that comes out every Monday at 6:00 UTC - eight weeks up to the last Monday, for the release rhythm
const MON0 = (() => { const d = new Date(); d.setUTCHours(6, 0, 0, 0); d.setUTCDate(d.getUTCDate() - ((d.getUTCDay() + 6) % 7)); if (d.getTime() > Date.now() - 3600e3) d.setUTCDate(d.getUTCDate() - 7); return d.getTime(); })();
const feed23 = () => `<?xml version="1.0" encoding="UTF-8"?><rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel>
<title>Weekly show</title><description>Every Monday</description>${Array.from({ length: 8 }, (_, k) => `<item><title>Week ${8 - k}</title><guid>w-${k}</guid>
<pubDate>${new Date(MON0 - k * 7 * 864e5).toUTCString()}</pubDate><enclosure url="http://127.0.0.1:${port}/a/23-${k}.wav" type="audio/wav" length="${AUDIO.length}"/></item>`).join('\n')}</channel></rss>`;
// Feed 24 (since 3.5.6): the same weekly podcast, but it declares its schedule (<podcast:updateFrequency>) and offers its cover in three
// sizes (<podcast:images>); the newest episode has the timed transcript of feed 22 (subtitles, read-along). Feed 25 declares itself
// finished.
const feed24 = () => `<?xml version="1.0" encoding="UTF-8"?><rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel>
<title>Declared show</title><description>Every Monday, says the feed</description><itunes:image href="http://127.0.0.1:${port}/img/240.png"/>
<podcast:updateFrequency rrule="FREQ=WEEKLY;BYDAY=MO" dtstart="${new Date(MON0 - 56 * 864e5).toISOString()}">Every Monday</podcast:updateFrequency>
<podcast:images srcset="http://127.0.0.1:${port}/img/243.png 3000w, http://127.0.0.1:${port}/img/241.png 150w, http://127.0.0.1:${port}/img/242.png 600w"/>
${Array.from({ length: 8 }, (_, k) => `<item><title>Declared ${8 - k}</title><guid>d-${k}</guid>
<pubDate>${new Date(MON0 - k * 7 * 864e5).toUTCString()}</pubDate><enclosure url="http://127.0.0.1:${port}/a/24-${k}.wav" type="audio/wav" length="${AUDIO.length}"/>
${k ? '' : `<podcast:transcript url="http://127.0.0.1:${port}/t/22.json" type="application/json"/>`}</item>`).join('\n')}</channel></rss>`;
const feed25 = () => feed23().replace('<title>Weekly show</title>', '<title>Finished show</title><podcast:updateFrequency complete="true">Finished</podcast:updateFrequency>')
  .replace('xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"', 'xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:podcast="https://podcastindex.org/namespace/1.0"')
  .replaceAll('<guid>w-', '<guid>fin-').replaceAll('/a/23-', '/a/25-');
const feed = (n) => `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel>
<title>Test podcast ${n}</title><description>Feed ${n} of the test</description><itunes:author>Tester</itunes:author><language>de</language>
<itunes:category text="Science"/><itunes:image href="http://127.0.0.1:${port}/img/${n}.png"/>
${n === 2 ? '<podcast:location geo="geo:52.52,13.405" osm="R62422">Berlin</podcast:location><podcast:license>cc-by-4.0</podcast:license>' : ''}
${[1, 2, 3].map((i) => `<item><title>Episode ${n}.${i}</title><guid>t${n}-e${i}</guid><pubDate>${new Date(Date.now() - i * 864e5).toUTCString()}</pubDate>
<description>Description of episode ${n}.${i}</description><enclosure url="http://127.0.0.1:${port}/a/${n}-${i}.wav" type="audio/wav" length="${AUDIO.length}"/>
${n === 2 && i === 1 ? `<podcast:soundbite startTime="0.4" duration="1">Best bit</podcast:soundbite><podcast:soundbite startTime="1" duration="1"/>` : ''}
${n === 2 && i === 1 ? `<podcast:location rel="creator">berlin</podcast:location><podcast:socialInteract protocol="activitypub" uri="http://127.0.0.1:${port}/@pod/42" accountId="@pod@127.0.0.1" priority="1"/>` : ''}
${n === 2 && i === 2 ? '<podcast:socialInteract protocol="disabled"/>' : ''}
${n === 2 && i === 1 ? `<podcast:alternateEnclosure type="audio/wav" bitrate="8000" length="2000" title="Small"><podcast:source uri="http://127.0.0.1:${port}/a/2-1-small.wav"/></podcast:alternateEnclosure>` : ''}
<itunes:duration>2</itunes:duration></item>`).join('\n')}
</channel></rss>`;
// Feed 3: seasons (itunes:season / podcast:season with a name), a trailer and a transcript
const feed3 = () => `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel>
<title>Test podcast 3</title><description>Seasons</description><podcast:guid>3a3a3a3a-0000-5000-8000-000000000003</podcast:guid><itunes:author>Tester</itunes:author><language>en</language>
${[['Trailer 3', 'trailer', null, null, 5], ['S1 E1', 'full', 1, 1, 4], ['S1 E2', 'full', 1, 2, 3], ['S2 E1', 'full', 2, 1, 2]].map(([t, type, se, no, d], i) => `<item>
<title>${t}</title><guid>t3-e${i}</guid><pubDate>${new Date(Date.now() - d * 864e5).toUTCString()}</pubDate><itunes:episodeType>${type}</itunes:episodeType>
${se === 2 ? '<podcast:season name="Second">2</podcast:season><podcast:episode>1</podcast:episode>' : se ? `<itunes:season>${se}</itunes:season><itunes:episode>${no}</itunes:episode>` : ''}
${i === 1 ? `<podcast:transcript url="http://127.0.0.1:${port}/t/3.vtt" type="text/vtt"/>` : ''}
<enclosure url="http://127.0.0.1:${port}/a/3-${i}.wav" type="audio/wav" length="${AUDIO.length}"/><itunes:duration>2</itunes:duration></item>`).join('\n')}
</channel></rss>`;
// Feed 9: live broadcasts (<podcast:liveItem>; the state of the first one is set by the test, liveStatus) and support links
// (<podcast:funding>, one without a text); an entry with an unknown state is left out. The stream is a long WAV file.
let liveStatus = 'pending';
const LIVE_AUDIO = wav(60);
const feed9 = () => `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel>
<title>Test live</title><description>Live broadcasts</description><itunes:author>Tester</itunes:author><language>en</language>
<podcast:funding url="https://example.org/support">Support us</podcast:funding><podcast:funding url="https://www.example.org/donate"></podcast:funding>
<podcast:funding url="javascript:alert(1)">Bad</podcast:funding>
<podcast:liveItem status="${liveStatus}" start="${new Date(Date.now() - 6e5).toISOString()}" end="${new Date(Date.now() + 36e5).toISOString()}">
<title>Live show</title><guid>live-1</guid><description>We are live</description><podcast:contentLink href="https://example.org/watch">Watch</podcast:contentLink>
<enclosure url="http://127.0.0.1:${port}/live.wav" type="audio/wav" length="0"/></podcast:liveItem>
<podcast:liveItem status="ended" start="${new Date(Date.now() - 3 * 864e5).toISOString()}"><title>Old show</title><guid>live-0</guid>
<enclosure url="http://127.0.0.1:${port}/live.wav" type="audio/wav" length="0"/></podcast:liveItem>
<podcast:liveItem status="bogus"><title>Broken</title><guid>live-x</guid></podcast:liveItem>
<item><title>Episode 9.1</title><guid>t9-e1</guid><pubDate>${new Date(Date.now() - 864e5).toUTCString()}</pubDate>
<enclosure url="http://127.0.0.1:${port}/a/9-1.wav" type="audio/wav" length="${AUDIO.length}"/><itunes:duration>2</itunes:duration></item>
</channel></rss>`;
// Feed 10: a podroll (<podcast:podroll>) - feed 1 (subscribed) by its address, feed 3 (known, no longer subscribed) only by its guid, feed 11 (not
// subscribed) by its address, an unknown guid (not resolvable without a Podcast Index key) and a music feed (left out)
const feed10 = () => `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel>
<title>Test roll</title><description>Podroll</description><itunes:author>Tester</itunes:author><language>en</language>
<podcast:podroll><podcast:remoteItem feedUrl="http://127.0.0.1:${port}/f1.xml"/><podcast:remoteItem feedGuid="3A3A3A3A-0000-5000-8000-000000000003"/>
<podcast:remoteItem feedUrl="http://127.0.0.1:${port}/f11.xml"/><podcast:remoteItem feedGuid="00000000-0000-5000-8000-0000000000ff"/>
<podcast:remoteItem feedUrl="http://127.0.0.1:${port}/f12.xml" medium="music"/></podcast:podroll>
<item><title>Episode 10.1</title><guid>t10-e1</guid><pubDate>${new Date(Date.now() - 864e5).toUTCString()}</pubDate>
<enclosure url="http://127.0.0.1:${port}/a/10-1.wav" type="audio/wav" length="${AUDIO.length}"/><itunes:duration>2</itunes:duration></item>
</channel></rss>`;
// Feed 13: putting new episodes into 'Up next' (updater::auto_queue): the test adds items (extra13: [guid, title, age in hours, type])
let extra13 = [];
const feed13 = () => feed(13).replace('</channel>', extra13.map(([g, t, hrs, type]) => `<item><title>${t}</title><guid>${g}</guid>
<pubDate>${new Date(Date.now() - hrs * 36e5).toUTCString()}</pubDate>${type ? `<itunes:episodeType>${type}</itunes:episodeType>` : ''}
<enclosure url="http://127.0.0.1:${port}/a/13-${g}.wav" type="audio/wav" length="${AUDIO.length}"/><itunes:duration>2</itunes:duration></item>`).join('\n') + '</channel>');
// A faulty WebVTT file: no header, no blank lines between the cues, times without fraction - and served as plain text
const BROKEN_VTT = '1\n00:00:01 --> 00:00:03\nHello zebra world\n2\n00:00:03 --> 00:00:05\nSecond line\n';
// Private feeds (7, 8) and their audio: only with the login user / secret (HTTP Basic), otherwise 401
const AUTH = 'Basic ' + Buffer.from('user:secret').toString('base64');
// Feed 14: one episode with spoken words (for the transcripts made on this device; espeak-ng makes the speech if it is installed)
let SPEECH = AUDIO;
try {
  const f = path.join(tmp, 'speech.wav');
  execFileSync('espeak-ng', ['-v', 'en', '-s', '140', '-w', f, 'Hello and welcome to the test podcast. Today we talk about zebras and their stripes.']);
  SPEECH = fs.readFileSync(f);
} catch { /* without espeak-ng: a tone, the recognition then finds no speech */ }
const feed14 = () => feed(14).replace(/<item>[\s\S]*<\/item>/, `<item><title>Spoken words</title><guid>t14-speech</guid><pubDate>${new Date().toUTCString()}</pubDate>
<enclosure url="http://127.0.0.1:${port}/speech.wav" type="audio/wav" length="${SPEECH.length}"/><itunes:duration>6</itunes:duration></item>`);
const pfeed = (n) => feed(n).replace(`Test podcast ${n}`, `Private ${n}`).replaceAll('/a/', '/pa/');
// A tiny Mastodon-style server for the comments (since 3.5.1): post 42 and its thread (two replies to it, one reply to a reply)
const acct = (u) => ({ username: u, display_name: u === 'pod' ? 'The Podcast' : '', acct: u + '@127.0.0.1', avatar_static: `http://127.0.0.1:${port}/img/1.png`, url: `http://127.0.0.1:${port}/@${u}` });
const status = (id, to, u, html, extra = {}) => ({ id, in_reply_to_id: to, created_at: '2026-01-02T10:00:00Z', url: `http://127.0.0.1:${port}/@${u}/${id}`, content: html,
  spoiler_text: '', sensitive: false, replies_count: 0, favourites_count: 1, account: acct(u), ...extra });
const COMMENTS = () => ({
  root: status('42', null, 'pod', '<p>New episode: what do you think?</p>'),
  context: { ancestors: [], descendants: [status('43', '42', 'anna', '<p>Great episode!<script>alert(1)</script></p>'), status('44', '43', 'ben', '<p>Agreed</p>'),
    status('45', '42', 'cara', '<p>Spoiler inside</p>', { spoiler_text: 'About the ending' })] },
});
const server = http.createServer((req, res) => {
  let m;
  if (req.url === '/api/v1/statuses/42') { res.writeHead(200, { 'content-type': 'application/json' }); res.end(JSON.stringify(COMMENTS().root)); return; }
  if (req.url === '/api/v1/statuses/42/context') { res.writeHead(200, { 'content-type': 'application/json' }); res.end(JSON.stringify(COMMENTS().context)); return; }
  if (/^\/(p\d+\.xml|pa\/)/.test(req.url) && req.headers.authorization !== AUTH) { res.writeHead(401, { 'www-authenticate': 'Basic realm="test"' }); res.end(); }
  else if ((m = /^\/p(\d+)\.xml$/.exec(req.url))) { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(pfeed(+m[1])); }
  else if (/^\/pa\/.*\.wav$/.test(req.url)) { res.writeHead(200, { 'content-type': 'audio/wav', 'content-length': AUDIO.length }); res.end(AUDIO); }
  else if (req.url === '/f22.xml') { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(feed22()); }
  else if (req.url === '/f23.xml') { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(feed23()); }
  else if (req.url === '/f24.xml') { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(feed24()); }
  else if (req.url === '/f25.xml') { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(feed25()); }
  else if (req.url === '/t/22.json') { res.writeHead(200, { 'content-type': 'application/json' }); res.end(TOC_JSON); }
  else if (req.url === '/f20.xml') { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(feed20()); }
  else if (req.url === '/f14.xml') { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(feed14()); }
  else if (req.url === '/speech.wav') { res.writeHead(200, { 'content-type': 'audio/wav', 'content-length': SPEECH.length }); res.end(SPEECH); }
  else if (req.url === '/f13.xml') { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(feed13()); }
  else if (req.url === '/f10.xml') { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(feed10()); }
  else if (req.url === '/f9.xml') { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(feed9()); }
  else if (req.url === '/live.wav') { res.writeHead(200, { 'content-type': 'audio/wav', 'content-length': LIVE_AUDIO.length }); res.end(LIVE_AUDIO); }
  else if (req.url === '/f3.xml') { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(feed3()); }
  else if (req.url === '/t/3.vtt') { res.writeHead(200, { 'content-type': 'text/plain' }); res.end(BROKEN_VTT); }
  else if ((m = /^\/f(\d+)\.xml$/.exec(req.url))) { res.writeHead(200, { 'content-type': 'application/rss+xml' }); res.end(feed(+m[1])); }
  else if (/^\/img\/\d+\.png$/.test(req.url)) { res.writeHead(200, { 'content-type': 'image/png' }); res.end(COVER); }
  else if (/^\/a\/.*\.wav$/.test(req.url)) { res.writeHead(200, { 'content-type': 'audio/wav', 'content-length': AUDIO.length }); res.end(AUDIO); }
  else { res.writeHead(404); res.end(); }
});
// Podping stream (since 3.5.4, podping.rs): a WebSocket at /podping on the same server (just the handshake and unmasked text frames - all
// the program needs); ppSend sends a message to every connection
const ppSockets = new Set();
server.on('upgrade', (req, socket) => {
  if (req.url !== '/podping') { socket.destroy(); return; }
  const accept = crypto.createHash('sha1').update(req.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
  socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
  ppSockets.add(socket);
  socket.on('data', () => {}); // (frames of the program - pings, close - are not needed)
  socket.on('error', () => ppSockets.delete(socket));
  socket.on('close', () => ppSockets.delete(socket));
});
function ppSend(msg) {
  const body = Buffer.from(JSON.stringify(msg));
  const head = body.length < 126 ? Buffer.from([0x81, body.length]) : Buffer.from([0x81, 126, body.length >> 8, body.length & 255]);
  for (const s of ppSockets) s.write(Buffer.concat([head, body]));
}
await new Promise((r) => server.listen(0, '127.0.0.1', r));
port = server.address().port;

/* ---------- program start through tauri-driver ---------- */
// Starts the program with its own data folder (PODCASTS_DATA) and optional settings; returns the WebDriver session and the end function
async function launch(name, settings) {
  const data = path.join(tmp, name);
  fs.mkdirSync(data, { recursive: true });
  // (the update at startup and the notice of new versions stay off: the test needs no internet)
  fs.writeFileSync(path.join(data, 'settings.json'), JSON.stringify({ onStart: false, updateCheck: false, interval: 'never', lang: 'en', ...settings }));
  const drv = spawn('tauri-driver', [], { env: { ...process.env, PODCASTS_DATA: data, PODCASTS_TEST_DIALOGS: dialogs, PODCASTS_PODPING_URL: `ws://127.0.0.1:${port}/podping`, PODCASTS_REMIND_SECS: '2' }, stdio: ['ignore', 'ignore', 'inherit'] });
  await new Promise((r) => setTimeout(r, 1500));
  const caps = { browserName: 'wry', 'tauri:options': { application: exe } };
  const d = await new Builder().usingServer('http://127.0.0.1:4444/').withCapabilities(caps).build();
  await d.wait(async () => d.executeScript('return !!(window.podcasts && document.querySelector("#main").children.length)'), 20000);
  // (errors of the page are collected and reported at the end)
  await d.executeScript(`window.__errors = []; addEventListener('error', (e) => __errors.push(String(e.message)));
    addEventListener('unhandledrejection', (e) => __errors.push('promise: ' + String(e.reason && (e.reason.stack || e.reason))));`);
  return { d, data, async quit() { try { await d.quit(); } catch { /* already gone */ } drv.kill(); await new Promise((r) => setTimeout(r, 1500)); } };
}
// Calls the interface of the UI: call(d, 'shows.list') -> window.podcasts.shows.list()
const call = (d, fn, ...args) => d.executeAsyncScript(`const done = arguments[arguments.length - 1];
  const f = ${JSON.stringify(fn)}.split('.').reduce((o, k) => o[k], window.podcasts);
  Promise.resolve(f(...${JSON.stringify(args)})).then((r) => done({ ok: r === undefined ? null : r }), (e) => done({ err: String(e) }));`)
  .then((r) => { if (r.err) throw new Error(`${fn}: ${r.err}`); return r.ok; });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const step = (t) => console.log('•', t);

let A, B;
try {
  /* 1. start */
  A = await launch('a', { syncDir });
  step('start');
  const env = await A.d.executeScript('return window.__PODCASTS__');
  assert.match(env.version, /^\d+\.\d+\.\d+$/);
  assert.equal(await A.d.getTitle(), 'AUTEVICO Mediaverse Podcasts');

  /* 2. subscribe */
  step('subscribe');
  const r1 = await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f1.xml`);
  const r2 = await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f2.xml`);
  assert.equal(r1.duplicate, false); assert.equal(r1.title, 'Test podcast 1');
  assert.equal((await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f1.xml`)).duplicate, true);
  const shows = await call(A.d, 'shows.list');
  assert.equal(shows.length, 2);
  assert.equal(await call(A.d, 'eps.count', { kind: 'show', showId: r1.showId }), 3);
  assert.equal(await call(A.d, 'eps.count', { kind: 'latest' }), 6);
  // the 'Shows' view shows both
  await A.d.executeScript('document.querySelector(\'[data-nav="shows"]\').click()');
  // (the view follows the change report of the core, which collects changes for a moment)
  let tiles = '';
  for (let k = 0; k < 20 && !(tiles.includes('Test podcast 1') && tiles.includes('Test podcast 2')); k++) {
    await sleep(250); tiles = await A.d.executeScript('return document.querySelector("#main").innerText');
  }
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'shows.png'), await A.d.takeScreenshot(), 'base64');
  assert.ok(tiles.includes('Test podcast 1') && tiles.includes('Test podcast 2'), 'shows view lists both podcasts: ' + tiles.slice(0, 300) +
    JSON.stringify(await A.d.executeScript('return window.__errors')));

  /* 3. covers */
  step('covers');
  const img = await A.d.executeAsyncScript(`const done = arguments[0]; const i = new Image();
    i.onload = () => done([i.naturalWidth, i.naturalHeight]); i.onerror = () => done('error');
    i.src = window.podcasts.art(${JSON.stringify(`http://127.0.0.1:${port}/img/1.png`)});`);
  assert.deepEqual(img, [256, 256], 'cover loaded through podcasts-art (smaller than 480 px: kept at its size)');

  /* 4. download and playback */
  step('download');
  const eps = await call(A.d, 'eps.range', { kind: 'show', showId: r1.showId }, 0, 10);
  const ep = eps[0];
  await call(A.d, 'dl.start', ep.id);
  let got = null;
  for (let k = 0; k < 40 && !(got && got.dl_state === 'done'); k++) { await sleep(250); got = await call(A.d, 'eps.get', ep.id); }
  assert.equal(got.dl_state, 'done', 'download finished');
  assert.ok(fs.existsSync(got.dl_path), 'downloaded file exists');
  step('playback from the media server');
  const media = await A.d.executeAsyncScript(`const done = arguments[0]; const a = new Audio(window.podcasts.mediaUrl(${ep.id}));
    a.onloadedmetadata = () => { a.currentTime = 1; }; a.onseeked = () => done({ dur: a.duration, t: a.currentTime });
    a.onerror = () => done({ err: a.error && a.error.code });`);
  assert.ok(!media.err, 'media server delivers the file: ' + JSON.stringify(media));
  assert.ok(Math.abs(media.dur - 2) < 0.1 && media.t >= 0.9, 'duration and seeking: ' + JSON.stringify(media));
  const mediaBad = await A.d.executeAsyncScript(`const done = arguments[0];
    fetch(window.podcasts.mediaUrl(${ep.id}).replace(/\\/[^/]+\\/(\\d+)$/, '/wrong/$1')).then((r) => done(r.status), () => done('blocked'));`);
  assert.notEqual(mediaBad, 200, 'media server refuses a wrong secret');
  await call(A.d, 'eps.progress', ep.id, 1.5, 2);
  await call(A.d, 'eps.setPlayed', eps[1].id, true);

  /* 5. queue, playlists, OPML */
  step('queue and playlists');
  await call(A.d, 'queue.add', eps[1].id); await call(A.d, 'queue.add', eps[2].id);
  assert.deepEqual(await call(A.d, 'queue.ids'), [eps[1].id, eps[2].id]);
  const pl = await call(A.d, 'playlists.create', 'My list');
  await call(A.d, 'playlists.add', pl, ep.id);
  const lists = await call(A.d, 'playlists.list');
  assert.equal(lists.length, 1); assert.equal(lists[0].name, 'My list');

  /* 5b. 'Continue Listening': hiding an episode (it comes back when it is heard again); resetting the statistics in the settings */
  step('continue listening: hide and come back');
  const contIds = async () => ((await call(A.d, 'home.sections', {})).find((s) => s.key === 'continue') || { items: [] }).items.map((x) => x.id);
  await call(A.d, 'eps.progress', eps[2].id, 30, 600);
  assert.ok((await contIds()).includes(eps[2].id), 'episode heard in part is in "Continue Listening"');
  await call(A.d, 'home.hideCont', eps[2].id);
  assert.ok(!(await contIds()).includes(eps[2].id), '"Don’t show again" hides it');
  await sleep(20); // (the next playback must be newer than the hiding, which stores the time of the last playback)
  await call(A.d, 'eps.progress', eps[2].id, 40, 600);
  assert.ok((await contIds()).includes(eps[2].id), 'listening again brings it back');
  // the menu of its card in the 'Recommendations' view offers the entry
  await A.d.executeScript('document.querySelector(\'[data-nav="home"]\').click()');
  let menuText = '';
  for (let k = 0; k < 20 && !menuText.includes('Don’t show again'); k++) {
    await sleep(250);
    menuText = await A.d.executeScript(`const c = document.querySelector('.card[data-ep="${eps[2].id}"]');
      if (!c) return ''; c.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 50, clientY: 50 }));
      const m = document.querySelector('.menu'); return m ? m.innerText : '';`);
  }
  assert.ok(menuText.includes('Don’t show again'), 'context menu of a "Continue Listening" card: ' + menuText);
  await A.d.executeScript('document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }))');
  step('statistics reset');
  await call(A.d, 'stats.add', eps[2].id, 120);
  assert.ok((await call(A.d, 'stats.get', 'all')).seconds >= 120, 'listening time recorded');
  await A.d.executeScript('openSettings()');
  await sleep(300);
  await A.d.executeScript('document.querySelector(\'.tabs [data-tab="misc"], .tabs button:last-child\').click()');
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'settings-misc.png'), await A.d.takeScreenshot(), 'base64');
  const resetBtn = await A.d.executeScript(`return [...document.querySelectorAll('.set-panel[data-tab="misc"] .set-act button')].map((b) => b.textContent).join('|')`);
  assert.equal(resetBtn, 'Reset statistics', 'reset button below the statistics option');
  await A.d.executeScript(`document.querySelector('.set-panel[data-tab="misc"] .set-act button').click()`);
  await sleep(200);
  await A.d.executeScript(`[...document.querySelectorAll('.sheet.confirm .btns .btn')].pop().click()`);
  let secsAfter = 1;
  for (let k = 0; k < 20 && secsAfter > 0; k++) { await sleep(150); secsAfter = (await call(A.d, 'stats.get', 'all')).seconds; }
  assert.equal(secsAfter, 0, 'statistics reset');
  await A.d.executeScript('document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }))');
  step('languages');
  const langs = await A.d.executeScript(`return ['pl', 'cs', 'sk', 'cy'].map((l) => { setLang(l); applyStatic(); return t('nav.home') + '/' + t('info.epsCount', { n: 3 }); })
    .concat((setLang('en'), applyStatic(), []))`);
  assert.deepEqual(langs, ['Polecane/3 odcinki', 'Doporučení/3 epizody', 'Odporúčania/3 epizódy', 'Argymhellion/3 pennod']);

  /* 5c. seasons, trailer, transcript repair and search, cast */
  step('seasons and trailer');
  const r3 = await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f3.xml`);
  const se = await call(A.d, 'shows.seasons', r3.showId);
  assert.deepEqual(se.seasons.map((x) => [x.season, x.name || null, x.n]), [[1, null, 2], [2, 'Second', 1]], 'seasons: ' + JSON.stringify(se.seasons));
  assert.equal(se.trailer && se.trailer.title, 'Trailer 3', 'trailer of the show');
  assert.equal(se.trailer.ep_type, 'trailer');
  const s1 = await call(A.d, 'eps.range', { kind: 'show', showId: r3.showId, season: 1 }, 0, 10);
  assert.deepEqual(s1.map((e) => e.title), ['S1 E1', 'S1 E2'], 'season 1 in the order of the episode numbers');
  step('transcript repair and search');
  const tr = await call(A.d, 'eps.transcript', s1[0].id);
  assert.ok(tr && tr.timed && tr.repaired, 'faulty transcript read as timed and marked repaired: ' + JSON.stringify(tr));
  // (short cues are joined into readable sections)
  assert.deepEqual(tr.segments.map((x) => [x.start, x.text]), [[1, 'Hello zebra world Second line']]);
  assert.equal(await call(A.d, 'eps.count', { kind: 'transcripts', q: 'zebra' }), 1, 'transcript search finds the episode');
  const hits = await call(A.d, 'eps.range', { kind: 'transcripts', q: 'zebra' }, 0, 10);
  assert.ok(hits[0].tr_hit && parseFloat(hits[0].tr_hit.split('\x1f')[0]) === 1 && hits[0].tr_hit.includes('\x02zebra\x03'), 'hit with its time: ' + JSON.stringify(hits[0].tr_hit));
  assert.equal(await call(A.d, 'eps.count', { kind: 'latest', q: 'zebra', fields: { tr: true } }), 1, 'normal search includes transcripts');
  await A.d.executeScript(`go({ name: 'transcripts', q: 'zebra' })`);
  let trText = '';
  for (let k = 0; k < 20 && !trText.includes('zebra'); k++) { await sleep(250); trText = await A.d.executeScript('return document.querySelector("#main").innerText'); }
  assert.ok(trText.includes('S1 E1') && trText.includes('zebra'), 'Transcripts view shows the hit: ' + trText.slice(0, 300));
  step('cast');
  assert.ok(await A.d.executeScript('return !!document.querySelector("#p-cast svg")'), 'cast button in the player');
  const disc = await call(A.d, 'cast.discover');
  assert.ok(Array.isArray(disc.devices) && disc.active === null, 'device search answers: ' + JSON.stringify(disc));
  await call(A.d, 'shows.unsubscribe', r3.showId);

  /* 5d. private feeds, bookmarks, sound, sleep timer fade */
  step('private feed: login');
  const purl = `http://127.0.0.1:${port}/p7.xml`;
  await assert.rejects(call(A.d, 'shows.subscribe', purl), /AUTH_REQUIRED/, 'without a login: AUTH_REQUIRED');
  await assert.rejects(call(A.d, 'shows.subscribe', purl, 'user', 'wrong'), /AUTH_FAILED/, 'wrong login: AUTH_FAILED');
  const rp = await call(A.d, 'shows.subscribe', purl, 'user', 'secret');
  assert.equal(rp.title, 'Private 7');
  assert.deepEqual(await call(A.d, 'auth.shows'), [rp.showId]);
  assert.equal((await call(A.d, 'shows.info', rp.showId)).auth_user, 'user');
  assert.ok(!JSON.stringify(await call(A.d, 'shows.get', rp.showId)).includes('secret'), 'the password never reaches the UI');
  const pEps = await call(A.d, 'eps.range', { kind: 'show', showId: rp.showId }, 0, 10);
  assert.equal(pEps.length, 3);
  step('private feed: streaming and download with the login');
  // (as the player loads it: a media element, with CORS as for the sound processing - fetch() from the page to the loopback address
  // counts as mixed content in the WebView)
  const st = await A.d.executeAsyncScript(`const done = arguments[0]; const a = new Audio(); a.crossOrigin = 'anonymous';
    a.onloadedmetadata = () => done({ dur: a.duration }); a.onerror = () => done({ err: a.error && a.error.code });
    a.src = window.podcasts.streamUrl(${pEps[0].id});`);
  assert.ok(!st.err && Math.abs(st.dur - 2) < 0.1, 'stream of a private episode through the media server: ' + JSON.stringify(st));
  await call(A.d, 'dl.start', pEps[1].id);
  let pd = null;
  for (let k = 0; k < 40 && !(pd && pd.dl_state === 'done'); k++) { await sleep(250); pd = await call(A.d, 'eps.get', pEps[1].id); }
  assert.equal(pd.dl_state, 'done', 'download of a private episode');
  step('private feed: login fields of the "Add feed" window');
  await A.d.executeScript(`openAddFeed(); document.querySelector('.sheet.export input[type=url]').value = ${JSON.stringify(`http://127.0.0.1:${port}/p8.xml`)};
    document.querySelector('.sheet.export .btns .btn:not(.sec)').click();`);
  let lf = null;
  for (let k = 0; k < 20 && !(lf && lf.open); k++) {
    await sleep(250);
    lf = await A.d.executeScript(`const l = document.querySelector('.sheet.export .feed-login'); return { open: !!l && !l.classList.contains('hidden'), err: document.querySelector('.sheet.export .err').textContent };`);
  }
  assert.ok(lf.open && /needs a login/.test(lf.err), 'login fields after 401: ' + JSON.stringify(lf));
  await A.d.executeScript(`const f = document.querySelectorAll('.sheet.export .feed-login input'); f[0].value = 'user'; f[1].value = 'secret';
    document.querySelector('.sheet.export .btns .btn:not(.sec)').click();`);
  let p8 = null;
  for (let k = 0; k < 20 && !p8; k++) { await sleep(250); p8 = (await call(A.d, 'shows.list')).find((x) => x.title === 'Private 8'); }
  assert.ok(p8, 'subscribed with the login of the window');
  assert.equal((await call(A.d, 'auth.shows')).length, 2);
  // (not passed on to device B in the sync test: B has no login)
  await call(A.d, 'shows.unsubscribe', rp.showId); await call(A.d, 'shows.unsubscribe', p8.id);

  step('bookmarks');
  await A.d.executeAsyncScript(`const done = arguments[0]; playEpisode(${ep.id}, { autostart: false }).then(() => {
    const go = () => { media.currentTime = 1; setTimeout(done, 300); };
    if (media.readyState >= 1) go(); else media.addEventListener('loadedmetadata', go, { once: true }); });`);
  await A.d.executeScript(`document.body.focus(); document.dispatchEvent(new KeyboardEvent('keydown', { code: 'KeyB', key: 'b', bubbles: true }))`);
  let bms = [];
  for (let k = 0; k < 20 && !bms.length; k++) { await sleep(200); bms = await call(A.d, 'bookmarks.list', ''); }
  assert.equal(bms.length, 1, 'key B sets a bookmark');
  assert.ok(Math.abs(bms[0].at - 1) < 0.3 && bms[0].episode_id === ep.id, 'at the position: ' + JSON.stringify(bms[0]));
  const bm2 = await call(A.d, 'bookmarks.add', ep.id, 0.5, 'Great quote');
  assert.equal((await call(A.d, 'bookmarks.list', 'quote')).length, 1, 'search in the notes');
  await call(A.d, 'bookmarks.note', bms[0].id, 'Second note');
  assert.deepEqual((await call(A.d, 'bookmarks.ofEp', ep.id)).map((b) => b.note), ['Great quote', 'Second note'], 'in the order of their place');
  await A.d.executeScript(`go({ name: 'bookmarks' })`);
  let bmText = '';
  for (let k = 0; k < 20 && !bmText.includes('Great quote'); k++) { await sleep(250); bmText = await A.d.executeScript('return document.querySelector("#main").innerText'); }
  assert.ok(bmText.includes('Great quote') && bmText.includes(ep.title), 'view "Bookmarks": ' + bmText.slice(0, 300));
  let marks = 0;
  for (let k = 0; k < 20 && marks < 2; k++) { await sleep(200); marks = await A.d.executeScript('return document.querySelectorAll("#scrub-marks i.bm").length'); }
  assert.equal(marks, 2, 'marks on the progress slider');
  const tmpBm = await call(A.d, 'bookmarks.add', ep.id, 1.8, 'to delete');
  await call(A.d, 'bookmarks.remove', tmpBm.id);
  assert.equal(await call(A.d, 'bookmarks.count'), 2, 'deleted');
  assert.ok(bm2.id > 0);

  step('sharing with a time');
  // (dialog of the playing episode from 1:05: the audio address gets #t=65)
  const share = await A.d.executeAsyncScript(`const done = arguments[0]; shareEpisode(${ep.id}, 65).then(() => {
    const prev = document.querySelector('.sheet.share .share-prev').value, time = document.querySelector('.sheet.share .share-time').value;
    const box = document.querySelector('.sheet.share .share-at input[type=checkbox]');
    box.checked = false; box.dispatchEvent(new Event('change'));
    const without = document.querySelector('.sheet.share .share-prev').value;
    document.querySelector('.sheet.share').parentNode.remove();
    done({ prev, time, without });
  });`);
  assert.equal(share.time, '1:05');
  assert.ok(share.prev.startsWith(ep.title) && share.prev.includes('1:05') && /#t=65$/m.test(share.prev), 'text with time: ' + share.prev);
  assert.ok(!share.without.includes('#t=') && !share.without.includes('1:05'), 'without time: ' + share.without);
  assert.equal(await A.d.executeScript('return parseClock("1:02:03") + "," + parseClock("90") + "," + parseClock("x:1")'), '3723,90,null');

  step('own keyboard shortcuts');
  assert.equal(await A.d.executeScript('return keysSection().querySelectorAll(".key-btn").length'), 32, 'all actions listed (8 more since 3.5.4, 1 since 3.5.5, 2 since 3.5.6)');
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ keys: { bookmark: 'Shift+KeyM' } }).then(done);`);
  assert.equal((await call(A.d, 'settings.get')).keys.bookmark, 'Shift+KeyM', 'stored');
  const press = (code, key, shift) => A.d.executeScript(`document.body.focus(); document.dispatchEvent(new KeyboardEvent('keydown', { code: '${code}', key: '${key}', shiftKey: ${!!shift}, bubbles: true }))`);
  await press('KeyB', 'b');
  await sleep(600);
  assert.equal(await call(A.d, 'bookmarks.count'), 2, 'the old key B does nothing any more');
  await press('KeyM', 'M', true);
  let bmCount = 2;
  for (let k = 0; k < 20 && bmCount < 3; k++) { await sleep(200); bmCount = await call(A.d, 'bookmarks.count'); }
  assert.equal(bmCount, 3, 'Shift+M sets the bookmark');
  for (const b of await call(A.d, 'bookmarks.ofEp', ep.id)) if (!b.note) await call(A.d, 'bookmarks.remove', b.id);
  assert.equal(await A.d.executeScript('return KEY_RESERVED.test("Ctrl+KeyF") && !KEY_RESERVED.test("Shift+KeyM") && keyLabel("")'), await A.d.executeScript('return t("keys.none")'));
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ keys: {} }).then(done);`);
  assert.equal(await A.d.executeScript('return keyOf("bookmark")'), 'KeyB', 'default again');
  // (since 3.5.4) the new actions have no key until one is assigned: 'Now Playing' on Shift+J
  assert.equal(await A.d.executeScript('return keyOf("nowPlaying") + "|" + keyOf("chapNext") + "|" + t("keys.a.quote")'), '||Share the current place as a quote');
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ keys: { nowPlaying: 'Shift+KeyJ' } }).then(done);`);
  await A.d.executeScript(`go({ name: 'bookmarks' })`);
  await press('KeyJ', 'J', true);
  let route = '';
  for (let k = 0; k < 20 && route !== 'nowplaying'; k++) { await sleep(150); route = await A.d.executeScript('return state.route.name'); }
  assert.equal(route, 'nowplaying', 'Shift+J opens Now Playing');
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ keys: {} }).then(done);`);

  /* 5e2. rewind after a pause (since 3.5.4, setting autoRewind): the longer the pause, the further back; off: exactly where it stopped */
  step('rewind after a pause');
  assert.equal(await A.d.executeScript('return [4e3, 6e3, 120e3, 2 * 3600e3, 2 * 864e5].map(rewindFor).join()'), '0,1,3,10,15');
  // (the playing episode, paused; a pause of 6 s is pretended at 1.8 s. togglePlay keeps the new place in state.lastTime - read at once,
  // as the source may be loaded anew; -1 = no rewind. First paused for sure and its 'pause' event handled - it would set pausedAt to now)
  const resume = () => A.d.executeAsyncScript(`const done = arguments[0];
    if (!media.paused) { state.wantPlay = false; media.pause(); }
    setTimeout(() => {
      media.currentTime = 1.8; state.lastTime = -1; pausedAt = Date.now() - 6000; togglePlay(); const at = state.lastTime;
      let over = false;
      const end = () => { if (over) return; over = true; state.wantPlay = false; media.pause(); setTimeout(() => done(at), 300); };
      if (!media.paused && media.readyState >= 3) end(); else { media.addEventListener('playing', end, { once: true }); setTimeout(end, 3000); }
    }, 400);`);
  const back1 = await resume();
  assert.ok(Math.abs(back1 - 0.8) < 0.05, 'back by 1 s: ' + back1);
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ autoRewind: false }).then(done);`);
  assert.equal((await call(A.d, 'settings.get')).autoRewind, false);
  const back0 = await resume();
  assert.equal(back0, -1, 'switched off: no rewind');
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ autoRewind: true }).then(done);`);

  /* 5e3. notes and bookmarks as Markdown (since 3.5.4, notesexport.rs) */
  step('notes as Markdown');
  const epFull = await call(A.d, 'eps.get', ep.id);
  const md = await call(A.d, 'notes.markdown', ep.id, 'ep', 'Notes and bookmarks');
  assert.equal(md.n, 1);
  assert.equal(md.name, `${epFull.show_title} - ${epFull.title}.md`);
  assert.ok(md.text.startsWith('# Notes and bookmarks\n') && md.text.includes(`## ${epFull.title}`) && md.text.includes(`*${epFull.show_title}*`), md.text);
  assert.ok(md.text.includes(`- **0:00** – Great quote ([▶](${epFull.audio_url.split('#')[0]}#t=0))`) && md.text.includes('- **0:01** – Second note'), md.text);
  const other = (await call(A.d, 'eps.range', { kind: 'show', showId: r1.showId }, 0, 10)).find((x) => x.id !== ep.id);
  assert.deepEqual(await call(A.d, 'notes.export', other.id, 'ep', 'x'), { n: 0 }, 'nothing to export');
  assert.deepEqual(await call(A.d, 'notes.export', 0, 'all', 'Notes and bookmarks'), { name: 'Podcasts notes.md', n: 1 });
  assert.ok(fs.readFileSync(path.join(dialogs, 'Podcasts notes.md'), 'utf8').includes('Second note'));
  fs.rmSync(path.join(dialogs, 'Podcasts notes.md'));
  await A.d.executeScript(`go({ name: 'bookmarks' })`);
  let exportBtn = false;
  for (let k = 0; k < 20 && !exportBtn; k++) { await sleep(150); exportBtn = await A.d.executeScript(`return [...document.querySelectorAll('#main button')].some((b) => b.textContent === 'Export notes…')`); }
  assert.ok(exportBtn, 'button in the view "Bookmarks"');

  /* 5e4. quotes (since 3.5.4): the window with the text and the picture; the picture is saved as PNG */
  step('quotes');
  const qt = await A.d.executeAsyncScript(`const done = arguments[0]; shareQuote(${ep.id}, '  Hello   world, this is a quote. ', 65, 'Ann').then(() => {
    const cv = document.querySelector('.quote-sheet .quote-pic canvas');
    done([document.querySelector('.quote-sheet textarea').value, cv && cv.width, cv && cv.height]); });`);
  assert.equal(qt[0].split('\n')[0], '“Hello world, this is a quote.”');
  assert.ok(qt[0].includes(`— Ann, ${epFull.title} · ${epFull.show_title} (1:05)`) && qt[0].endsWith('#t=65'), qt[0]);
  assert.deepEqual(qt.slice(1), [1080, 1080]);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'quote.png'), await A.d.takeScreenshot(), 'base64');
  const pngName = `${epFull.show_title} - ${epFull.title} (1-05).png`;
  await A.d.executeScript(`[...document.querySelectorAll('.quote-sheet .btns button')].find((b) => b.textContent === 'Save picture').click()`);
  for (let k = 0; k < 30 && !fs.existsSync(path.join(dialogs, pngName)); k++) await sleep(200);
  assert.equal(fs.readFileSync(path.join(dialogs, pngName)).toString('latin1', 1, 4), 'PNG', 'picture saved');
  fs.rmSync(path.join(dialogs, pngName));
  assert.deepEqual(await call(A.d, 'notes.saveQuote', 'data:image/png;base64,' + Buffer.from('not a picture').toString('base64'), 'x').catch((e) => String(e)).then((r) => typeof r), 'string', 'no PNG: refused');
  await A.d.executeScript(`document.querySelector('.quote-sheet').parentNode.remove()`);

  /* 5f. live broadcasts (<podcast:liveItem>) and support links (<podcast:funding>) */
  step('live broadcasts and support links');
  const goView = (r) => A.d.executeAsyncScript(`const done = arguments[0]; closeOverlay(); go(${JSON.stringify(r)}).then(() => setTimeout(done, 400));`);
  const prevEp = await A.d.executeScript('return state.ep && state.ep.id');
  const r9 = await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f9.xml`);
  let lv = await call(A.d, 'live.show', r9.showId);
  assert.deepEqual(lv.map((l) => [l.title, l.state]), [['Live show', 'pending'], ['Old show', 'ended']], 'announced and ended, unknown state left out: ' + JSON.stringify(lv.map((l) => [l.title, l.state])));
  assert.equal(lv[0].link, 'https://example.org/watch');
  assert.deepEqual(await call(A.d, 'live.now'), [], 'nothing running yet');
  assert.deepEqual(JSON.parse((await call(A.d, 'shows.get', r9.showId)).funding).map((f) => [f.url, f.text]),
    [['https://example.org/support', 'Support us'], ['https://www.example.org/donate', '']], 'support links (no javascript: address)');
  // the show goes live: notification (the system notification is caught) and 'Live now'
  await A.d.executeScript('window.__notes = []; api.notify = (title, body) => { __notes.push([title, body]); return Promise.resolve(false); }');
  liveStatus = 'live';
  await call(A.d, 'shows.refresh', r9.showId);
  const now = await call(A.d, 'live.now');
  assert.deepEqual(now.map((l) => [l.title, l.show_title]), [['Live show', 'Test live']]);
  assert.equal((await call(A.d, 'live.show', r9.showId))[0].id, lv[0].id, 'the broadcast keeps its id');
  let notes = [];
  for (let k = 0; k < 20 && !notes.length; k++) { await sleep(200); notes = await A.d.executeScript('return __notes'); }
  assert.deepEqual(notes, [['Test live is live now', 'Live show']], 'notification');
  // show page: support links and the section 'Live'; 'Listen live' plays the stream
  await goView({ name: 'show', id: r9.showId });
  const page9 = await A.d.executeScript(`return { fund: [...document.querySelectorAll('#main .funding button')].map((b) => b.textContent),
    rows: [...document.querySelectorAll('#main .live-row')].map((r) => r.className + ':' + r.querySelector('.t').textContent) }`);
  assert.deepEqual(page9.fund, ['Support us', 'example.org']);
  assert.deepEqual(page9.rows, ['live-row live:Live show', 'live-row ended:Old show']);
  await A.d.executeScript('document.querySelector("#main .live-row.live .btns .btn:not(.sec)").click()');
  let lp = null;
  for (let k = 0; k < 30 && !(lp && lp.playing); k++) {
    await sleep(200);
    lp = await A.d.executeScript('return { live: !!(state.ep && state.ep.live), title: $("#np-title").textContent, rem: el.rem.textContent, src: media.src, playing: !media.paused && media.currentTime > 0 }');
  }
  assert.ok(lp.live && lp.title === 'Live show' && lp.src.endsWith('/live.wav'), 'live stream in the player: ' + JSON.stringify(lp));
  assert.ok(lp.playing, 'the stream plays');
  assert.equal(lp.rem, 'LIVE', 'instead of the remaining time');
  assert.equal(await A.d.executeScript('return markBtn.disabled'), true, 'no bookmarks in a live broadcast');
  await A.d.executeScript('togglePlay()');
  // the start page lists the running broadcast
  await goView({ name: 'home' });
  assert.equal(await A.d.executeScript('return [...document.querySelectorAll("#main .live-row .t")].map((x) => x.textContent).join()'), 'Live show');
  // the broadcast ends
  liveStatus = 'ended';
  await call(A.d, 'shows.refresh', r9.showId);
  assert.deepEqual(await call(A.d, 'live.now'), [], 'nothing running any more');
  assert.deepEqual((await call(A.d, 'live.show', r9.showId)).map((l) => l.state), ['ended', 'ended']);
  // (running again for the accessibility check of its page below; the show is unsubscribed, its page stays reachable)
  liveStatus = 'live';
  await call(A.d, 'shows.refresh', r9.showId);
  // (the episode of before back in the player, paused, for the next steps)
  if (prevEp) await A.d.executeAsyncScript(`const done = arguments[0]; playEpisode(${prevEp}, { autostart: false }).then(done);`);
  await call(A.d, 'shows.unsubscribe', r9.showId);

  /* 5f2. podroll (<podcast:podroll>) */
  step('podroll');
  const r10 = await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f10.xml`);
  const roll = await call(A.d, 'podroll.show', r10.showId);
  assert.deepEqual(roll.map((x) => [x.title, !!x.showId]), [['Test podcast 1', true], ['Test podcast 3', false], ['Test podcast 11', false]],
    'resolved by address, by the guid of a known show and by loading the feed: ' + JSON.stringify(roll.map((x) => x.title)));
  const rollHome = await call(A.d, 'podroll.home');
  assert.deepEqual(rollHome.map((sec) => [sec.key, sec.items.map((x) => [x.title, x.by])]), [['podroll', [['Test podcast 3', ['Test roll']], ['Test podcast 11', ['Test roll']]]]], 'start page: only what is not subscribed');
  await goView({ name: 'show', id: r10.showId });
  let rollDom = null;
  for (let k = 0; k < 20 && !(rollDom && rollDom.cards.length); k++) {
    await sleep(200);
    rollDom = await A.d.executeScript(`const sec = [...document.querySelectorAll('#main .home-sec')].find((x) => x.querySelector('h2').textContent.startsWith('Recommended by'));
      return sec ? { title: sec.querySelector('h2').textContent, cards: [...sec.querySelectorAll('.card.pod')].map((c) => c.querySelector('.t').textContent + '|' + c.querySelector('.a').textContent) } : null`);
  }
  assert.deepEqual(rollDom, { title: 'Recommended by Test roll', cards: ['Test podcast 1|Subscribed', 'Test podcast 3|Tester', 'Test podcast 11|Tester'] });
  await goView({ name: 'home' });
  let homeRoll = '';
  for (let k = 0; k < 20 && !homeRoll; k++) { await sleep(200); homeRoll = await A.d.executeScript(`const sec = [...document.querySelectorAll('#main .home-sec')].find((x) => x.querySelector('h2').textContent === 'Recommended by your podcasts');
    return sec ? [...sec.querySelectorAll('.card.pod .t')].map((x) => x.textContent).join() : ''`); }
  assert.equal(homeRoll, 'Test podcast 3,Test podcast 11', 'section of the start page');
  // switched off in the settings: nothing is shown or looked up
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ podroll: false }).then(done);`);
  assert.deepEqual(await call(A.d, 'podroll.show', r10.showId), []);
  assert.deepEqual(await call(A.d, 'podroll.home'), []);
  await goView({ name: 'show', id: r10.showId });
  await sleep(500);
  assert.equal(await A.d.executeScript(`return [...document.querySelectorAll('#main .home-sec h2')].some((x) => x.textContent.startsWith('Recommended by'))`), false, 'no section when off');
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ podroll: true }).then(done);`);
  await call(A.d, 'shows.unsubscribe', r10.showId);

  /* 5f3. smart playlists (smartlist.rs): rules, limit and order, updating by themselves, no episodes by hand, the view and the editor */
  step('smart playlists');
  const url2 = `http://127.0.0.1:${port}/f2.xml`;
  const titlesOf = async (sc) => (await call(A.d, 'eps.range', sc, 0, 50)).map((x) => x.title);
  assert.deepEqual(await call(A.d, 'playlists.preview', { conds: [{ k: 'shows', v: [url2] }] }), { n: 3, secs: 6 }, 'preview of the rules');
  const smartId = await call(A.d, 'playlists.createSmart', 'Smart test', { conds: [{ k: 'shows', v: [url2] }, { k: 'state', v: 'unplayed' }, { k: 'bogus', v: 1 }], sort: 'oldest', limit: 2 });
  const smartSc = { kind: 'playlist', playlistId: smartId };
  assert.deepEqual(await titlesOf(smartSc), ['Episode 2.3', 'Episode 2.2'], 'oldest first, at most 2');
  assert.equal(await call(A.d, 'eps.count', smartSc), 2);
  const smart = await call(A.d, 'playlists.get', smartId);
  assert.equal(smart.n, 2);
  assert.deepEqual(smart.rules.conds.map((c) => c.k), ['shows', 'state'], 'unknown rules dropped');
  // the list follows the episodes: a played one drops out, the next one comes in
  const e23 = (await call(A.d, 'eps.range', { kind: 'show', showId: r2.showId }, 0, 10)).find((x) => x.title === 'Episode 2.3');
  await call(A.d, 'eps.setPlayed', e23.id, true);
  assert.deepEqual(await titlesOf(smartSc), ['Episode 2.2', 'Episode 2.1'], 'played episode dropped out');
  await call(A.d, 'eps.setPlayed', e23.id, false);
  assert.equal(await call(A.d, 'playlists.add', smartId, e23.id), false, 'no episodes by hand');
  // 'at least one rule', newest first; the search field searches inside the list
  await call(A.d, 'playlists.setRules', smartId, { match: 'any', conds: [{ k: 'text', v: 'Episode 2.1' }, { k: 'text', v: 'Episode 2.3' }], sort: 'newest' });
  assert.deepEqual(await titlesOf(smartSc), ['Episode 2.1', 'Episode 2.3'], 'one rule is enough');
  assert.deepEqual(await titlesOf({ ...smartSc, q: '2.3' }), ['Episode 2.3'], 'search inside the list');
  // the playlist picker of an episode does not offer smart playlists
  assert.ok((await call(A.d, 'playlists.list')).some((x) => x.id === smartId && x.rules && x.n === 2));
  // the view: 'Smart playlist' in the info line, 'Edit rules', and the editor with its preview
  await goView({ name: 'playlist', id: smartId });
  let smartView = null;
  for (let k = 0; k < 20 && !(smartView && smartView.rows === 2); k++) {
    await sleep(200);
    smartView = await A.d.executeScript(`return { info: document.querySelector('#main .pl-head .au').textContent, edit: [...document.querySelectorAll('#main .pl-head .btn')].some((b) => b.textContent === 'Edit rules'),
      rows: document.querySelectorAll('#main .ep[data-ep]').length }`);
  }
  assert.ok(smartView.info.startsWith('Smart playlist · 2 episodes') && smartView.edit && smartView.rows === 2, 'view of a smart playlist: ' + JSON.stringify(smartView));
  await A.d.executeScript(`[...document.querySelectorAll('#main .pl-head .btn')].find((b) => b.textContent === 'Edit rules').click()`);
  let prev = '';
  for (let k = 0; k < 20 && !prev; k++) { await sleep(200); prev = await A.d.executeScript(`const p = document.querySelector('.sheet.smart .sm-preview'); return p ? p.textContent : ''`); }
  assert.ok(prev.startsWith('Currently: 2 episodes'), 'preview in the editor: ' + prev);
  assert.equal(await A.d.executeScript(`return document.querySelectorAll('.sheet.smart .sm-rule').length`), 2, 'the rules in the editor');
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'smart-editor.png'), await A.d.takeScreenshot(), 'base64');
  // editing: remove the second rule and save - then only 'Episode 2.1' (and same titles of other podcasts: none)
  await A.d.executeScript(`document.querySelectorAll('.sheet.smart .sm-rule .icon-btn')[1].click()`);
  await A.d.executeScript(`[...document.querySelectorAll('.sheet.smart .btns .btn')].find((b) => b.textContent === 'Save').click()`);
  await sleep(300);
  assert.deepEqual(await titlesOf(smartSc), ['Episode 2.1'], 'rules saved from the editor');

  /* 5f4. ratings and 'Favorites' (since 3.4.0): set and remove, order and filters, the smart playlist rule, the view, the stars */
  step('ratings and favorites');
  const eps2 = await call(A.d, 'eps.range', { kind: 'show', showId: r2.showId }, 0, 10);
  const e2 = (n) => eps2.find((x) => x.title === 'Episode 2.' + n);
  await call(A.d, 'eps.setRating', e2(1).id, 4);
  await call(A.d, 'eps.setRating', e2(2).id, 9); // (clamped to 5)
  await call(A.d, 'eps.setRating', e2(3).id, 2);
  assert.deepEqual(await titlesOf({ kind: 'rated' }), ['Episode 2.2', 'Episode 2.1', 'Episode 2.3'], 'best first');
  assert.deepEqual(await titlesOf({ kind: 'rated', minRating: 3 }), ['Episode 2.2', 'Episode 2.1'], 'minimum rating');
  assert.deepEqual(await titlesOf({ kind: 'rated', showIds: [r9.showId] }), [], 'podcast filter');
  assert.equal((await call(A.d, 'eps.get', e2(2).id)).rating, 5);
  assert.deepEqual(await call(A.d, 'eps.ratedShows'), [{ id: r2.showId, title: 'Test podcast 2' }]);
  assert.equal((await call(A.d, 'playlists.preview', { conds: [{ k: 'rating', v: 4 }] })).n, 2, 'smart playlist rule "rating"');
  // the view: rows with small stars (and the rating in the summary for screen readers)
  await goView({ name: 'favorites' });
  let fav = null;
  for (let k = 0; k < 20 && !(fav && fav.rows === 3); k++) {
    await sleep(200);
    fav = await A.d.executeScript(`return { rows: document.querySelectorAll('#main .ep[data-ep]').length, stars: [...document.querySelectorAll('#main .ep .ep-stars')].map((s) => s.textContent),
      label: (document.querySelector('#main .ep[data-ep]') || { getAttribute: () => '' }).getAttribute('aria-label'), bar: document.querySelectorAll('#main .fav-bar select').length }`);
  }
  assert.deepEqual(fav.stars, ['★★★★★', '★★★★', '★★'], 'stars in the rows: ' + JSON.stringify(fav));
  assert.ok(fav.label.includes('Rating: 5 of 5 stars') && fav.bar === 2, 'summary and filters: ' + JSON.stringify(fav));
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'favorites.png'), await A.d.takeScreenshot(), 'base64');
  // the stars of the episode window: a click chooses, a click on the chosen star removes the rating
  await A.d.executeAsyncScript(`const done = arguments[0]; openEpisode(${e2(1).id}).then(() => setTimeout(done, 300));`);
  assert.equal(await A.d.executeScript(`return document.querySelectorAll('.sheet .stars .star.on').length`), 4);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'episode-stars.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript(`document.querySelectorAll('.sheet .stars .star')[2].click()`);
  await sleep(300);
  assert.equal((await call(A.d, 'eps.get', e2(1).id)).rating, 3, 'star clicked');
  assert.equal(await A.d.executeScript(`return document.querySelector('.sheet .stars .star[aria-checked=true]').getAttribute('aria-label')`), '3 of 5 stars');
  await A.d.executeScript(`document.querySelectorAll('.sheet .stars .star')[2].click()`);
  await sleep(300);
  assert.equal((await call(A.d, 'eps.get', e2(1).id)).rating, 0, 'rating removed');
  await A.d.executeScript('closeOverlay()');
  await call(A.d, 'eps.setRating', e2(1).id, 4);
  assert.ok(await A.d.executeScript(`return ['rate1', 'rate5', 'rate0'].every((k) => KEY_ACTIONS.some((a) => a[0] === k && a[1] === ''))`), 'keyboard actions without keys');

  /* 5f5. putting new episodes into 'Up next' (updater::auto_queue): not the back catalogue, at the top / at the end, no trailers or old
     episodes, the highest size of 'Up next' */
  step('new episodes into Up next');
  const q0 = await call(A.d, 'queue.ids');
  await call(A.d, 'queue.clear');
  const r13 = await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f13.xml`);
  await call(A.d, 'shows.setAutoQueue', r13.showId, 2);
  assert.equal((await call(A.d, 'shows.info', r13.showId)).auto_queue, 2);
  await call(A.d, 'shows.refresh', r13.showId);
  assert.deepEqual(await call(A.d, 'queue.ids'), [], 'nothing without new episodes');
  const first13 = (await call(A.d, 'eps.range', { kind: 'show', showId: r13.showId }, 0, 10))[0];
  await call(A.d, 'queue.add', first13.id, false);
  extra13 = [['a', 'New A', 2], ['b', 'New B', 1], ['tr', 'Trailer', 1, 'trailer'], ['old', 'Old one', 24 * 30]];
  await call(A.d, 'shows.refresh', r13.showId);
  const titleOfId = async (ids) => Promise.all(ids.map(async (id) => (await call(A.d, 'eps.get', id)).title));
  assert.deepEqual(await titleOfId(await call(A.d, 'queue.ids')), ['New A', 'New B', first13.title], 'at the top, oldest first, no trailer or old episode');
  await call(A.d, 'shows.update', r13.showId, { auto_queue: 1 });
  extra13.push(['c', 'New C', 0.5]);
  await call(A.d, 'shows.refresh', r13.showId);
  assert.deepEqual((await titleOfId(await call(A.d, 'queue.ids'))).slice(-1), ['New C'], 'at the end');
  // highest size: 10 - of 8 new episodes only 6 fit (4 are there); nothing is pushed out
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ queueMax: 10 }).then(done);`);
  for (let k = 0; k < 8; k++) extra13.push(['m' + k, 'More ' + k, 0.2 - k * 0.01]);
  await call(A.d, 'shows.refresh', r13.showId);
  const q13 = await titleOfId(await call(A.d, 'queue.ids'));
  assert.equal(q13.length, 10, 'highest size: ' + q13);
  assert.deepEqual(q13.slice(0, 4), ['New A', 'New B', first13.title, 'New C']);
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ queueMax: 50 }).then(done);`);
  // Podping (since 3.5.4, podping.rs): a message of the (local) stream with the feed address refreshes the podcast at once; other
  // addresses do nothing
  step('podping');
  let pps = {};
  for (let k = 0; k < 75 && !pps.connected; k++) { await sleep(200); pps = await call(A.d, 'podping.status'); }
  assert.ok(pps.on && pps.connected && pps.hits === 0, 'connected: ' + JSON.stringify(pps));
  extra13.push(['pp', 'Podping news', 0.1]);
  ppSend({ n: 1, p: [{ i: 'tx1', p: { version: '1.0', medium: 'podcast', reason: 'update', iris: ['https://elsewhere.example/feed.xml'] } }] });
  ppSend({ n: 2, p: [{ i: 'tx2', p: { version: '1.0', medium: 'podcast', reason: 'update', iris: [`http://127.0.0.1:${port}/f13.xml`] } }] });
  let ppTitles = [];
  for (let k = 0; k < 50 && !ppTitles.includes('Podping news'); k++) { await sleep(200); ppTitles = (await call(A.d, 'eps.range', { kind: 'show', showId: r13.showId }, 0, 30)).map((x) => x.title); }
  assert.ok(ppTitles.includes('Podping news'), 'refreshed by Podping: ' + ppTitles);
  pps = await call(A.d, 'podping.status');
  assert.equal(pps.hits, 1);
  assert.equal(pps.lastTitle, (await call(A.d, 'shows.info', r13.showId)).title);
  // the settings and the menus
  await A.d.executeAsyncScript('const done = arguments[0]; settingsTab = "pod"; openSettings().then(() => setTimeout(done, 300));');
  assert.equal(await A.d.executeScript(`return [...document.querySelectorAll('.sheet.set .set-row')].some((r) => r.textContent.startsWith('Add automatically up to'))`), true);
  let ppHint = '';
  for (let k = 0; k < 20 && !ppHint.includes('Connected.'); k++) { await sleep(150); ppHint = await A.d.executeScript(`return [...document.querySelectorAll('.sheet.set .set-hint')].map((x) => x.textContent).find((x) => x.startsWith('Many podcast hosts')) || ''`); }
  assert.ok(ppHint.includes('Connected.') && ppHint.includes('Last: '), 'state in the settings: ' + ppHint);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'podping.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript('closeOverlay(); settingsTab = "ui";');
  await call(A.d, 'shows.unsubscribe', r13.showId);
  await call(A.d, 'queue.clear');
  for (const id of q0) await call(A.d, 'queue.add', id, false);

  /* 5f6. groups of the podcasts (groups.rs, since 3.4.1): set (cleaned), list, the group row of 'Shows', smart rule, rename/merge, delete */
  step('groups of podcasts');
  assert.deepEqual(await call(A.d, 'groups.set', r2.showId, ['News', ' news ', 'Kids,Fun']), ['News', 'Kids Fun'], 'cleaned');
  await call(A.d, 'shows.update', r1.showId, { groups: ['News'] });
  assert.deepEqual(await call(A.d, 'groups.list'), [{ name: 'Kids Fun', n: 1 }, { name: 'News', n: 2 }]);
  assert.deepEqual((await call(A.d, 'shows.info', r2.showId)).groups, ['News', 'Kids Fun']);
  assert.equal((await call(A.d, 'playlists.preview', { conds: [{ k: 'groups', v: ['Kids Fun'] }] })).n, 3, 'smart playlist rule "group"');
  await A.d.executeAsyncScript('const done = arguments[0]; loadShows().then(done);');
  await goView({ name: 'shows' });
  const grpRow = async () => A.d.executeScript(`return { btns: [...document.querySelectorAll('#main .grp-row .chip')].map((b) => b.textContent + (b.getAttribute('aria-pressed') === 'true' ? '*' : '')),
    tiles: document.querySelectorAll('#main .tile').length }`);
  let gr = null;
  for (let k = 0; k < 20 && !(gr && gr.btns.length === 3); k++) { await sleep(200); gr = await grpRow(); }
  assert.deepEqual(gr.btns, ['All*', 'Kids Fun (1)', 'News (2)'], 'group row');
  await A.d.executeScript(`[...document.querySelectorAll('#main .grp-row .chip')][1].click()`);
  await sleep(400);
  gr = await grpRow();
  assert.ok(gr.btns[1].endsWith('*') && gr.tiles === 1, 'one group shown: ' + JSON.stringify(gr));
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'groups.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript(`[...document.querySelectorAll('#main .grp-row .chip')][0].click()`);
  await sleep(300);
  assert.equal(await call(A.d, 'groups.rename', 'Kids Fun', 'news'), 1);
  assert.deepEqual((await call(A.d, 'shows.info', r2.showId)).groups, ['News'], 'merged with the same name');
  assert.equal(await call(A.d, 'groups.delete', 'News'), 2);
  assert.deepEqual(await call(A.d, 'groups.list'), []);
  await call(A.d, 'groups.set', r2.showId, ['Kids']); // (for the accessibility check of the windows; removed afterwards)
  await A.d.executeAsyncScript('const done = arguments[0]; loadShows().then(done);');

  /* 5f7. notes on episodes (since 3.4.1): set (trimmed), the mark in the rows, the search field 'Notes', smart rule, the note field */
  step('notes on episodes');
  await call(A.d, 'eps.setNote', e2(1).id, '  Remember the zebra part  ');
  assert.equal((await call(A.d, 'eps.get', e2(1).id)).note, 'Remember the zebra part');
  assert.equal((await call(A.d, 'eps.range', { kind: 'show', showId: r2.showId }, 0, 10)).find((x) => x.id === e2(1).id).has_note, 1);
  const onlyNotes = { name: false, eps: false, desc: false, tr: false, notes: true };
  assert.deepEqual(await titlesOf({ kind: 'show', showId: r2.showId, q: 'zebra', fields: onlyNotes }), ['Episode 2.1'], 'found by its note');
  assert.deepEqual(await titlesOf({ kind: 'show', showId: r2.showId, q: 'zebra', fields: { ...onlyNotes, notes: false, eps: true } }), [], 'not without the field');
  assert.equal((await call(A.d, 'playlists.preview', { conds: [{ k: 'note', v: true }] })).n, 1, 'smart playlist rule "has a note"');
  // the note field of the episode window saves by itself; the row shows the note sign
  await A.d.executeAsyncScript(`const done = arguments[0]; openEpisode(${e2(2).id}).then(() => setTimeout(done, 300));`);
  await A.d.executeScript(`const ta = document.querySelector('.sheet .note-ta'); ta.value = 'Typed note'; ta.dispatchEvent(new Event('input'));`);
  await sleep(1300);
  assert.equal((await call(A.d, 'eps.get', e2(2).id)).note, 'Typed note', 'saved while typing');
  assert.equal(await A.d.executeScript(`return document.querySelector('.sheet .note-st').textContent`), 'Note saved');
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'note.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript('closeOverlay()');
  await goView({ name: 'show', id: r2.showId });
  let noteMarks = 0;
  for (let k = 0; k < 20 && noteMarks !== 2; k++) { await sleep(200); noteMarks = await A.d.executeScript(`return document.querySelectorAll('#main .ep .ep-note').length`); }
  assert.equal(noteMarks, 2, 'note signs in the rows');
  assert.ok(await A.d.executeScript(`return SEARCH_FIELDS.some(([k]) => k === 'notes')`), 'search option "Notes"');

  /* 5f8. other versions of the media file (alternates.rs, since 3.4.2): the versions, the setting, the own choice, the episode window */
  step('versions of the media file');
  const main1 = `http://127.0.0.1:${port}/a/2-1.wav`, small1 = `http://127.0.0.1:${port}/a/2-1-small.wav`;
  let alts = await call(A.d, 'eps.alternates', e2(1).id);
  assert.deepEqual(alts.versions.map((v) => [v.url, !!v.main, v.current]), [[main1, true, true], [small1, false, false]]);
  const mediaUrl = async (want) => {
    let mu = null;
    for (let k = 0; k < 25 && mu !== want; k++) { if (k) await sleep(200); mu = (await call(A.d, 'eps.get', e2(1).id)).media_url; }
    return mu;
  };
  await call(A.d, 'settings.set', { altPref: 'small' });
  assert.equal(await mediaUrl(small1), small1, "setting 'smallest file'");
  alts = await call(A.d, 'eps.setAlt', e2(1).id, main1);
  assert.equal(alts.choice, main1);
  assert.equal(await mediaUrl(''), '', 'own choice: the file of the feed');
  await call(A.d, 'eps.setAlt', e2(1).id, 'http://elsewhere.invalid/x.wav');
  assert.equal((await call(A.d, 'eps.alternates', e2(1).id)).choice, main1, 'a file the feed does not offer is not taken');
  await call(A.d, 'eps.setAlt', e2(1).id, '');
  assert.equal(await mediaUrl(small1), small1, 'automatic again');
  await A.d.executeAsyncScript(`const done = arguments[0]; openEpisode(${e2(1).id}).then(() => setTimeout(done, 600));`);
  const altOpts = await A.d.executeScript(`return [...document.querySelectorAll('.sheet .alt-row option')].map((o) => o.textContent)`);
  assert.equal(altOpts.length, 3, 'automatic + 2 versions: ' + JSON.stringify(altOpts));
  assert.ok(altOpts[0].startsWith('Automatic: Small (WAV · 8 kbit/s'), altOpts[0]);
  assert.ok(altOpts[1].startsWith('Feed’s file'), altOpts[1]);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'versions.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript(`const s = document.querySelector('.sheet .alt-row select'); s.value = ${JSON.stringify(main1)}; s.dispatchEvent(new Event('change'));`);
  await sleep(500);
  assert.equal((await call(A.d, 'eps.get', e2(1).id)).alt_choice, main1, 'chosen in the episode window');
  await A.d.executeScript('closeOverlay()');
  await call(A.d, 'eps.setAlt', e2(1).id, '');
  await call(A.d, 'settings.set', { altPref: 'feed' });
  assert.equal(await mediaUrl(''), '', "back to the setting 'file of the feed'");

  /* 5f9. transcripts made on this device (whisper.rs, since 3.4.2): state, the settings tab; with a model (E2E_WHISPER_MODEL = path of
     ggml-tiny.bin) also a real transcription of spoken words, the transcript in the panel, the search and deleting it */
  step('transcripts made on this device');
  const ts = await call(A.d, 'tr.status');
  assert.deepEqual(ts.models.map((m) => [m.name, m.installed]), [['tiny', false], ['base', false], ['small', false]]);
  assert.equal(await call(A.d, 'tr.start', e2(3).id), false, 'no model yet');
  await A.d.executeAsyncScript('const done = arguments[0]; settingsTab = "tr"; openSettings().then(() => setTimeout(done, 300));');
  const trTab = await A.d.executeScript(`return { rows: document.querySelectorAll('.set-panel[data-tab="tr"] .tr-model').length,
    btns: [...document.querySelectorAll('.set-panel[data-tab="tr"] .tr-model button')].map((b) => b.textContent), shown: !document.querySelector('.set-panel[data-tab="tr"]').classList.contains('hidden') }`);
  if (ts.supported) assert.deepEqual(trTab, { rows: 3, btns: ['Download', 'Download', 'Download'], shown: true });
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'tr-settings.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript('closeOverlay(); settingsTab = "ui";');
  if (process.env.E2E_WHISPER_MODEL && ts.supported) {
    fs.mkdirSync(path.join(tmp, 'a', 'Whisper'), { recursive: true });
    fs.copyFileSync(process.env.E2E_WHISPER_MODEL, path.join(tmp, 'a', 'Whisper', 'ggml-tiny.bin'));
    await call(A.d, 'settings.set', { trModel: 'tiny', trLang: 'en' });
    const r14 = await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f14.xml`);
    const sp = (await call(A.d, 'eps.range', { kind: 'show', showId: r14.showId }, 0, 5))[0];
    await A.d.executeScript('window.__trEv = []; api.on("tr:job", (d) => window.__trEv.push(d));');
    assert.equal(await call(A.d, 'tr.start', sp.id), true);
    let jobs = null;
    for (let k = 0; k < 600 && (jobs === null || jobs.length); k++) { await sleep(300); jobs = (await call(A.d, 'tr.status')).jobs; }
    assert.deepEqual(jobs, [], 'transcription finished');
    const tr = await call(A.d, 'eps.transcript', sp.id);
    const trEv = await A.d.executeScript('return window.__trEv');
    assert.ok(tr && tr.local && tr.timed && tr.segments.length, 'a transcript: ' + JSON.stringify(tr).slice(0, 200) + ' events: ' + JSON.stringify(trEv.slice(-3)));
    const words = tr.segments.map((x) => x.text).join(' ').toLowerCase();
    // (the tiny model hears the synthetic voice of espeak-ng only roughly: the clear words are checked)
    assert.ok(words.includes('welcome') && words.includes('podcast'), 'recognised: ' + words);
    assert.equal((await call(A.d, 'eps.extras', sp.id)).localTr, true);
    assert.ok((await titlesOf({ kind: 'transcripts', q: 'welcome' })).includes('Spoken words'), 'found by the transcript search');
    await A.d.executeAsyncScript(`const done = arguments[0]; xcache.delete(${sp.id}); openPanel('transcript', ${sp.id}); setTimeout(done, 800);`);
    assert.ok(await A.d.executeScript(`return !!document.querySelector('.tr-local') && document.querySelectorAll('.tr-seg').length > 0`), 'shown with its note');
    if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'tr-local.png'), await A.d.takeScreenshot(), 'base64');
    await A.d.executeScript('closePanel()');
    await call(A.d, 'tr.delete', sp.id);
    assert.equal((await call(A.d, 'eps.extras', sp.id)).localTr, false, 'deleted');
    await call(A.d, 'shows.unsubscribe', r14.showId);
    await call(A.d, 'settings.set', { trModel: '' });
  }

  /* 5f10. soundbites (since 3.5.0): from the feed, in the episode window and 'Now playing', a click plays just the part */
  step('soundbites');
  assert.deepEqual((await call(A.d, 'eps.extras', e2(1).id)).soundbites, [{ start: 0.4, dur: 1, title: 'Best bit' }, { start: 1, dur: 1, title: '' }]);
  await A.d.executeAsyncScript(`const done = arguments[0]; openEpisode(${e2(1).id}).then(() => setTimeout(done, 700));`);
  assert.deepEqual(await A.d.executeScript(`return [...document.querySelectorAll('.sheet .sb-i .ch-t')].map((x) => x.textContent)`), ['Best bit', 'Soundbite at 0:01']);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'soundbites.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript(`document.querySelector('.sheet .sb-play').click()`);
  let clip = null;
  for (let k = 0; k < 40 && !(clip && clip.paused && clip.t > 1); k++) { await sleep(150); clip = await A.d.executeScript('return { paused: media.paused, t: media.currentTime, id: state.ep && state.ep.id, clip: !!state.clip }'); }
  assert.ok(clip.paused && clip.id === e2(1).id && !clip.clip && clip.t >= 1.3 && clip.t < 1.95, 'stopped at the end of the part: ' + JSON.stringify(clip));
  await A.d.executeScript('closeOverlay()');

  /* 5f10b. equalizer (since 3.5.1): presets, the five sliders, a moved slider makes the curve the own one; the Web Audio chain */
  step('equalizer');
  await A.d.executeAsyncScript('const done = arguments[0]; settingsTab = "pod"; openSettings().then(() => setTimeout(done, 300));');
  const eqSel = await A.d.executeScript(`const s = document.querySelector('.eq-box select'); return { v: s.value, opts: [...s.options].map((o) => o.textContent), sliders: document.querySelectorAll('.eq-box input[type=range]').length,
    off: document.querySelector('.eq-box input[type=range]').disabled }`);
  assert.deepEqual(eqSel, { v: 'off', opts: ['Off', 'Clearer speech', 'Less bass', 'More bass', 'Headphones', 'Small speakers', 'Custom'], sliders: 5, off: true });
  await A.d.executeAsyncScript(`const done = arguments[0]; const s = document.querySelector('.eq-box select'); s.value = 'lessBass'; s.dispatchEvent(new Event('change')); setTimeout(done, 500);`);
  assert.equal((await call(A.d, 'settings.get')).eq, 'lessBass');
  const eqOn = await A.d.executeScript(`return { gains: sound.eq && sound.eq.bands.map((b) => b.gain.value), types: sound.eq && sound.eq.bands.map((b) => b.type), vals: [...document.querySelectorAll('.eq-box .eq-v')].map((x) => x.textContent) }`);
  assert.deepEqual(eqOn, { gains: [-9, -4, 0, 0, 0], types: ['lowshelf', 'peaking', 'peaking', 'peaking', 'highshelf'], vals: ['−9 dB', '−4 dB', '0 dB', '0 dB', '0 dB'] });
  await A.d.executeScript(`document.querySelector('.eq-box').scrollIntoView({ block: 'center' })`);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'equalizer.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeAsyncScript(`const done = arguments[0]; const r = document.querySelectorAll('.eq-box input[type=range]')[4]; r.value = '5'; r.dispatchEvent(new Event('input')); r.dispatchEvent(new Event('change')); setTimeout(done, 500);`);
  const eqSet = await call(A.d, 'settings.get');
  assert.deepEqual([eqSet.eq, eqSet.eqBands], ['custom', [-9, -4, 0, 0, 5]]);
  assert.equal(await A.d.executeScript(`return document.querySelector('.eq-box select').value`), 'custom');
  // (values out of range are clamped by the core)
  await call(A.d, 'settings.set', { eqBands: [30, -30, 0.4, 0, 1] });
  assert.deepEqual((await call(A.d, 'settings.get')).eqBands, [12, -12, 0, 0, 1]);
  await call(A.d, 'settings.set', { eq: 'off', eqBands: [0, 0, 0, 0, 0] });
  await A.d.executeScript('SET.eq = "off"; soundApply(); closeOverlay()');

  /* 5f10c. place and license (since 3.5.1): buttons on the podcast page and in the episode window, 'More from this place' */
  step('place and license');
  const show2 = await call(A.d, 'shows.get', e2(1).show_id);
  assert.deepEqual([JSON.parse(show2.place), JSON.parse(show2.license)], [{ name: 'Berlin', lat: 52.52, lon: 13.405, osm: 'R62422', rel: 'subject' },
    { name: 'cc-by-4.0', url: 'https://creativecommons.org/licenses/by/4.0/' }]);
  await A.d.executeAsyncScript(`const done = arguments[0]; go({ name: 'show', id: ${e2(1).show_id} }); setTimeout(done, 800);`);
  assert.deepEqual(await A.d.executeScript(`return [...document.querySelectorAll('.meta-row .meta-chip')].map((x) => x.textContent)`), ['Place: Berlin', 'License: cc-by-4.0']);
  await A.d.executeAsyncScript(`const done = arguments[0]; openPlace({ name: 'Berlin', osm: 'R62422' }).then(() => setTimeout(done, 300));`);
  const place = await A.d.executeScript(`return { h: document.querySelector('.place-sheet h2').textContent.trim(), items: [...document.querySelectorAll('.place-sheet .place-t b')].map((x) => x.textContent) }`);
  // (the podcast by its place and its first episode by the same name in other letter case)
  assert.deepEqual(place, { h: 'Berlin', items: ['Test podcast 2', 'Episode 2.1'] });
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'place.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript('closeOverlay()');

  /* 5f10d. comments (since 3.5.1): loaded only after a click, the post and its replies by depth, a content warning, 'disabled' */
  step('comments');
  await A.d.executeAsyncScript(`const done = arguments[0]; openEpisode(${e2(1).id}).then(() => setTimeout(done, 700));`);
  assert.deepEqual(await A.d.executeScript(`return [...document.querySelectorAll('.sheet .meta-chip')].map((x) => x.textContent)`), ['Made in: berlin']);
  assert.equal(await A.d.executeScript(`return document.querySelectorAll('.sheet .cm-i').length`), 0, 'nothing loaded before the click');
  await A.d.executeScript(`document.querySelector('.sheet .cm-show').click()`);
  let cms = null;
  for (let k = 0; k < 30 && !(cms && cms.length); k++) { await sleep(150); cms = await A.d.executeScript(`return [...document.querySelectorAll('.sheet .cm-i')].map((x) => [x.querySelector('.cm-who b').textContent, getComputedStyle(x).getPropertyValue('--d').trim(), x.querySelector('.cm-t').textContent])`); }
  assert.deepEqual(cms, [['The Podcast', '0', 'New episode: what do you think?'], ['anna', '1', 'Great episode!'], ['ben', '2', 'Agreed'], ['cara', '1', 'Spoiler inside']]);
  assert.deepEqual(await A.d.executeScript(`return { script: document.querySelectorAll('.sheet .cm-t script').length, cw: document.querySelector('.sheet .cm-cw summary').textContent, n: document.querySelector('.sheet .cm-n').textContent,
    open: [...document.querySelectorAll('.sheet .cm-act .btn')].map((b) => b.textContent) }`), { script: 0, cw: 'About the ending', n: '3 replies', open: ['Open on 127.0.0.1', 'Reload'] });
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'comments.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript('closeOverlay()');
  const cmOff = await call(A.d, 'eps.comments', e2(2).id);
  assert.deepEqual([cmOff.protocol, cmOff.disabled], ['disabled', true]);
  assert.equal((await call(A.d, 'eps.comments', e2(3).id)).protocol, '');

  /* 5f11. mini player and tray icon (since 3.5.0): the window becomes small with only the player, and back; the tray setting */
  step('mini player and tray icon');
  const size0 = await A.d.executeScript('return [innerWidth, innerHeight]');
  await A.d.executeAsyncScript('const done = arguments[0]; toggleMini().then(() => setTimeout(done, 800));');
  const mini = await A.d.executeScript(`return { on: document.documentElement.classList.contains('mini'), w: innerWidth, h: innerHeight,
    side: getComputedStyle($('#sidebar')).display, play: getComputedStyle($('#p-play')).display, pressed: $('#p-mini').getAttribute('aria-pressed') }`);
  assert.ok(mini.on && mini.pressed === 'true' && mini.side === 'none' && mini.play !== 'none', JSON.stringify(mini));
  assert.ok(mini.w <= 460 && mini.h <= 200, 'small window: ' + JSON.stringify(mini));
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'mini.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeAsyncScript('const done = arguments[0]; menuCommand("mini"); setTimeout(done, 800);');
  const full = await A.d.executeScript(`return { on: document.documentElement.classList.contains('mini'), w: innerWidth, h: innerHeight }`);
  assert.ok(!full.on && Math.abs(full.w - size0[0]) < 40 && Math.abs(full.h - size0[1]) < 40, 'back to the size before: ' + JSON.stringify([size0, full]));
  await A.d.executeAsyncScript('const done = arguments[0]; settingsTab = "ui"; openSettings().then(() => setTimeout(done, 300));');
  const trayChecks = await A.d.executeScript(`return [...document.querySelectorAll('.set-panel[data-tab="ui"] .set-check')].map((l) => [l.textContent, l.querySelector('input').checked, l.querySelector('input').disabled])
    .filter(([x]) => /notification area/.test(x))`);
  assert.deepEqual(trayChecks, [['Show an icon in the notification area of the taskbar', true, false], ['Keep running in the notification area when the window is closed', false, false]]);
  await A.d.executeScript('closeOverlay()');
  await call(A.d, 'settings.set', { tray: false });
  await call(A.d, 'settings.set', { tray: true });
  assert.equal((await call(A.d, 'settings.get')).tray, true);

  /* 5f12. sharing playlists (since 3.5.0, playlistshare.rs): a podcast list becomes a playlist - a subscribed podcast, one loaded without
     subscribing it, an episode that is gone; a file that is no podcast list. (Saving goes through the system's dialog: see the unit test.) */
  step('sharing playlists');
  const listXml = `<?xml version="1.0" encoding="UTF-8"?><rss version="2.0" xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel>
    <title>Shared list</title><podcast:medium>podcastL</podcast:medium>
    <podcast:remoteItem feedUrl="http://127.0.0.1:${port}/f2.xml" itemGuid="t2-e2"/>
    <podcast:remoteItem feedUrl="http://127.0.0.1:${port}/f15.xml" itemGuid="t15-e1"/>
    <podcast:remoteItem feedUrl="http://127.0.0.1:${port}/f15.xml" itemGuid="gone" title="Gone episode"/></channel></rss>`;
  const imp = await call(A.d, 'playlists.import', listXml);
  assert.deepEqual([imp.name, imp.n, imp.nMissing, imp.missing], ['Shared list', 2, 1, ['Gone episode']]);
  const shared = await call(A.d, 'eps.range', { kind: 'playlist', playlistId: imp.id }, 0, 10);
  assert.deepEqual(shared.map((x) => x.title), ['Episode 2.2', 'Episode 15.1']);
  assert.equal((await call(A.d, 'shows.get', shared[1].show_id)).subscribed, 0, 'loaded, not subscribed');
  await assert.rejects(call(A.d, 'playlists.import', '<rss><channel><title>A feed</title></channel></rss>'), /Not a podcast list/);
  await A.d.executeAsyncScript(`const done = arguments[0]; go({ name: 'playlist', id: ${imp.id} }); setTimeout(() => { sharePlaylist({ id: ${imp.id}, name: 'Shared list' }); setTimeout(done, 300); }, 600);`);
  assert.deepEqual(await A.d.executeScript(`return [...document.querySelectorAll('.pl-share .btn')].map((b) => b.textContent)`), ['Cancel', 'M3U playlist', 'Podcast list']);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'share-playlist.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript('closeOverlay()');
  await call(A.d, 'playlists.delete', imp.id);

  /* 5f13. import from other apps (since 3.5.2, appimport.rs): an AntennaPod database export (its real table layout, shortened) with a
     podcast subscribed here, a new one and one no longer subscribed there; the history: played, a position, a favourite */
  step('import from other apps');
  const { DatabaseSync } = await import('node:sqlite');
  const apFile = path.join(tmp, 'AntennaPodBackup.db');
  const apDb = new DatabaseSync(apFile);
  apDb.exec(`CREATE TABLE Feeds (id INTEGER PRIMARY KEY, title TEXT, custom_title TEXT, download_url TEXT, state INTEGER DEFAULT 0);
    CREATE TABLE FeedItems (id INTEGER PRIMARY KEY, title TEXT, read INTEGER, feed INTEGER, item_identifier TEXT);
    CREATE TABLE FeedMedia (id INTEGER PRIMARY KEY, position INTEGER, feeditem INTEGER, download_url TEXT, playback_completion_date INTEGER, last_played_time INTEGER);
    CREATE TABLE Favorites (id INTEGER PRIMARY KEY, feeditem INTEGER, feed INTEGER);
    INSERT INTO Feeds VALUES (1, 'Test podcast 2', '', 'http://127.0.0.1:${port}/f2.xml', 0), (2, 'Plan podcast', '', 'http://127.0.0.1:${port}/f20.xml', 0),
      (3, 'Old', '', 'http://127.0.0.1:${port}/f21.xml', 1);
    INSERT INTO FeedItems VALUES (20, 'Plan 1', 1, 2, 't20-e1'), (21, 'Plan 2', 0, 2, 't20-e2'), (22, 'Plan 3', 0, 2, 't20-e3');
    INSERT INTO FeedMedia VALUES (1, 0, 20, 'http://127.0.0.1:${port}/a/20-1.wav', 1700000000000, 1700000000000),
      (2, 61500, 21, 'http://127.0.0.1:${port}/a/20-2.wav', 0, 1700000500000), (3, 0, 22, 'http://127.0.0.1:${port}/a/20-3.wav', 0, 0);
    INSERT INTO Favorites VALUES (1, 22, 2);`);
  apDb.close();
  fs.writeFileSync(path.join(dialogs, 'pick.txt'), apFile);
  await A.d.executeScript('openAppImport()');
  await A.d.wait(async () => A.d.executeScript(`return !!document.querySelector('.ai-sheet .btns .btn:not(.sec)')`), 5000);
  await A.d.executeScript(`document.querySelector('.ai-sheet .btns .btn:not(.sec)').click()`);
  await A.d.wait(async () => A.d.executeScript(`return !!document.querySelector('.ai-found')`), 10000);
  assert.deepEqual(await A.d.executeScript(`return [document.querySelector('.ai-found').textContent, ...[...document.querySelectorAll('.ai-sheet li')].map((l) => l.textContent).slice(0, 1),
    document.querySelector('.ai-sheet .set-check').textContent, document.querySelector('.ai-sheet .set-check input').checked]`),
    ['Found: backup of AntennaPod', '2 subscriptions', 'Subscribe to 1 podcast that is missing here', true]);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'appimport.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript(`document.querySelector('.ai-go').click()`);
  await A.d.wait(async () => A.d.executeScript(`return !!document.querySelector('.ai-result')`), 20000);
  assert.deepEqual(await A.d.executeScript(`return [...document.querySelectorAll('.ai-result li')].map((l) => l.textContent)`),
    ['1 podcast subscribed', '1 episode marked as played', '1 position taken over', '1 favorite saved']);
  await A.d.executeScript('closeOverlay()');
  const planShow = (await call(A.d, 'shows.list')).find((x) => x.title === 'Plan podcast');
  assert.ok(planShow, 'the new podcast is subscribed');
  const planEps = await call(A.d, 'eps.range', { kind: 'show', showId: planShow.id }, 0, 10);
  const pe = (n) => planEps.find((x) => x.title === 'Plan ' + n);
  assert.deepEqual([pe(1).played, Math.round(pe(2).position * 10) / 10, pe(3).saved, pe(4).played, pe(4).position],
    [1, 61.5, 1, 0, 0], JSON.stringify(planEps.map((x) => [x.title, x.played, x.position, x.saved])));
  // (a file that is no export of a podcast app)
  fs.writeFileSync(path.join(dialogs, 'pick.txt'), path.join(root, 'package.json'));
  assert.deepEqual(await call(A.d, 'appImport.read'), { error: 'unknown' });
  await call(A.d, 'appImport.cancel');
  fs.rmSync(path.join(dialogs, 'pick.txt'));

  /* 5f14. listening time planner and 'ends at' (since 3.5.2, planner.rs): begun episodes first, then by the chosen order, only what fits */
  step('listening time planner');
  await call(A.d, 'groups.set', planShow.id, ['Plan']);
  // 30 minutes, shortest first: Plan 2 (begun, rest 538.5 s), Plan 4 (5 min) - 839 s rounded; Plan 3 (20 min) does not fit any more; Plan 1 is played
  const plan30 = await call(A.d, 'queue.plan', 30, 1, 'Plan', 'short', 0);
  assert.deepEqual([plan30.eps.map((x) => x.title), plan30.secs], [['Plan 2', 'Plan 4'], 839]);
  // 45 minutes, newest first; at double speed 30 minutes hold all three (oldest first: Plan 4 is the oldest)
  assert.deepEqual((await call(A.d, 'queue.plan', 45, 1, 'Plan', 'new', 0)).eps.map((x) => x.title), ['Plan 2', 'Plan 3', 'Plan 4']);
  assert.deepEqual((await call(A.d, 'queue.plan', 30, 2, 'Plan', 'old', 0)).eps.map((x) => x.title), ['Plan 2', 'Plan 4', 'Plan 3']);
  assert.deepEqual((await call(A.d, 'queue.plan', 30, 1, 'Nothing', 'new', 0)).eps, []);
  const qBefore = await call(A.d, 'queue.ids');
  await A.d.executeAsyncScript(`const done = arguments[0]; go({ name: 'nowplaying' }); setTimeout(done, 800);`);
  await A.d.executeScript(`document.querySelector('.q-plan').click()`);
  await A.d.wait(async () => A.d.executeScript(`return document.querySelectorAll('.plan-i').length > 0 || /No matching/.test(document.querySelector('.plan-sum')?.textContent || '')`), 5000);
  await A.d.executeAsyncScript(`const done = arguments[0]; const s = document.querySelectorAll('.plan-opts select');
    s[1].value = 'Plan'; s[1].dispatchEvent(new Event('change')); s[0].value = '30'; s[0].dispatchEvent(new Event('change'));
    s[2].value = 'short'; s[2].dispatchEvent(new Event('change')); setTimeout(done, 800);`);
  assert.deepEqual(await A.d.executeScript(`return [document.querySelector('.plan-sum').textContent, [...document.querySelectorAll('.plan-i b')].map((b) => b.textContent)]`),
    ['2 episodes · 14 min', ['Plan 2', 'Plan 4']]);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'planner.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript(`[...document.querySelectorAll('.plan-sheet .btns .btn')].find((b) => !b.classList.contains('sec')).click()`);
  let qAfter = [];
  for (let k = 0; k < 20 && qAfter.length < qBefore.length + 2; k++) { await sleep(150); qAfter = await call(A.d, 'queue.ids'); }
  assert.deepEqual(qAfter.slice(-2), [pe(2).id, pe(4).id]);
  const rem = await call(A.d, 'queue.remaining', 0);
  assert.ok(rem.secs >= 838.5, JSON.stringify(rem));
  let endText = '';
  for (let k = 0; k < 20 && !/ends at/.test(endText); k++) { await sleep(200); endText = await A.d.executeScript(`return document.querySelector('.q-end')?.textContent || ''`); }
  assert.match(endText, /^\d+ (h|min).* left · ends at /, endText);
  await call(A.d, 'queue.clear');
  for (const id of qBefore) await call(A.d, 'queue.add', id, false);
  assert.deepEqual(await call(A.d, 'queue.ids'), qBefore);

  /* 5f16. local audio files and audio books (since 3.5.3, local.rs): a folder with two books - one with its files in natural order
     and a cover, one in the disc folders 'CD 1' / 'CD 2' - becomes two podcasts; files count as downloaded, never deleted */
  step('local audio files');
  const lib = path.join(tmp, 'Audiobooks');
  fs.mkdirSync(path.join(lib, 'Book A'), { recursive: true });
  fs.mkdirSync(path.join(lib, 'Book B', 'CD 1'), { recursive: true }); fs.mkdirSync(path.join(lib, 'Book B', 'CD 2'));
  fs.writeFileSync(path.join(lib, 'Book A', '10 Ten.wav'), AUDIO); fs.writeFileSync(path.join(lib, 'Book A', '2 Two.wav'), AUDIO);
  fs.writeFileSync(path.join(lib, 'Book A', 'cover.png'), COVER); fs.writeFileSync(path.join(lib, 'Book A', 'notes.txt'), 'not audio');
  fs.writeFileSync(path.join(lib, 'Book B', 'CD 1', 'Part.wav'), AUDIO); fs.writeFileSync(path.join(lib, 'Book B', 'CD 2', 'Part.wav'), AUDIO);
  fs.writeFileSync(path.join(dialogs, 'pick.txt'), lib);
  await A.d.executeScript(`document.getElementById('btn-local').click()`);
  let books = [];
  for (let k = 0; k < 40 && books.length < 2; k++) { await sleep(200); books = (await call(A.d, 'shows.list')).filter((x) => /^local:/.test(x.feed_url)); }
  assert.deepEqual(books.map((x) => x.title).sort(), ['Book A', 'Book B']);
  const bookA = books.find((x) => x.title === 'Book A'), bookB = books.find((x) => x.title === 'Book B');
  assert.match(bookA.image_url, /^local-art:/, 'cover from cover.png');
  const epsA = await call(A.d, 'eps.range', { kind: 'show', showId: bookA.id }, 0, 10);
  assert.deepEqual(epsA.map((x) => [x.title, x.dl_state]), [['2 Two', 'done'], ['10 Ten', 'done']]);
  assert.deepEqual((await call(A.d, 'eps.range', { kind: 'show', showId: bookB.id }, 0, 10)).map((x) => x.title), ['Part', 'Part']);
  assert.equal(await call(A.d, 'local.next', epsA[0].id), epsA[1].id, 'the next file of the book');
  assert.equal(await call(A.d, 'local.next', epsA[1].id), null);
  const latestTitles = (await call(A.d, 'eps.range', { kind: 'latest' }, 0, 500)).map((x) => x.title);
  assert.ok(!latestTitles.includes('2 Two'), 'local files are not in Latest Episodes');
  // the file plays through the local media server like a download; deleting the 'download' keeps the file
  const localRes = await fetch(await A.d.executeScript(`return api.mediaUrl(${epsA[0].id})`));
  assert.deepEqual([localRes.status, (await localRes.arrayBuffer()).byteLength], [200, AUDIO.length]);
  await call(A.d, 'dl.remove', epsA[0].id);
  assert.ok(fs.existsSync(path.join(lib, 'Book A', '2 Two.wav')));
  assert.equal((await call(A.d, 'eps.get', epsA[0].id)).dl_state, 'done');
  // the show page: folder line, 'Read folder again', 'Remove'; no automatic downloads
  await A.d.executeAsyncScript(`const done = arguments[0]; go({ name: 'show', id: ${bookA.id} }); setTimeout(done, 800);`);
  assert.equal(await A.d.executeScript(`return document.querySelector('.local-path')?.textContent`), 'Local folder · ' + path.join(lib, 'Book A'));
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'local-book.png'), await A.d.takeScreenshot(), 'base64');
  // reading the folder again: a new file in its place, a removed one gone
  fs.writeFileSync(path.join(lib, 'Book A', '3 Three.wav'), AUDIO); fs.rmSync(path.join(lib, 'Book A', '10 Ten.wav'));
  await call(A.d, 'shows.refresh', bookA.id);
  assert.deepEqual((await call(A.d, 'eps.range', { kind: 'show', showId: bookA.id }, 0, 10)).map((x) => x.title), ['2 Two', '3 Three']);
  // a folder without audio files
  fs.mkdirSync(path.join(tmp, 'Empty')); fs.writeFileSync(path.join(dialogs, 'pick.txt'), path.join(tmp, 'Empty'));
  assert.deepEqual(await call(A.d, 'local.addFolder'), { added: [], none: true });
  fs.rmSync(path.join(dialogs, 'pick.txt'));
  await call(A.d, 'shows.unsubscribe', bookA.id); await call(A.d, 'shows.unsubscribe', bookB.id);
  assert.ok(fs.existsSync(path.join(lib, 'Book A', '2 Two.wav')), 'removing the podcast keeps the files');
  await A.d.executeScript('go({ name: "shows" })');

  /* 5f17. table of contents from a transcript (since 3.5.3, toc.rs): an episode without chapters, with a transcript of three topics */
  step('table of contents');
  const r22 = await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f22.xml`);
  const tocEp = (await call(A.d, 'eps.range', { kind: 'show', showId: r22.showId }, 0, 5))[0];
  assert.equal((await call(A.d, 'eps.extras', tocEp.id)).maybeChapters, true);
  const toc = await call(A.d, 'eps.chapters', tocEp.id);
  assert.equal(toc.length, 3, JSON.stringify(toc));
  assert.ok(toc.every((c) => c.gen) && toc[0].start === 0 && Math.abs(toc[1].start - 300) <= 60 && Math.abs(toc[2].start - 600) <= 60, JSON.stringify(toc));
  TOC_TOPICS.forEach((t, k) => assert.ok(t.filter((w) => toc[k].title.includes(w)).length >= 2, toc[k].title));
  await A.d.executeAsyncScript(`const done = arguments[0]; openPanel('chapters', ${tocEp.id}); setTimeout(done, 800);`);
  assert.deepEqual(await A.d.executeScript(`return [document.querySelector('.toc-hint')?.textContent, document.querySelectorAll('.ch-list .ch-i').length]`),
    ['Made automatically from the transcript', 3]);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'toc.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript('closePanel()');
  // switched off: no chapters
  await call(A.d, 'settings.set', { autoToc: false });
  assert.deepEqual(await call(A.d, 'eps.chapters', tocEp.id), []);
  await call(A.d, 'settings.set', { autoToc: true });
  await call(A.d, 'shows.unsubscribe', r22.showId);

  /* 5f14b. (since 3.5.5) own chapters: cleaning, chapter list with edit buttons, Podcasting 2.0 export, deleting brings back the
     chapters before; the sleep timer by chapters stops at the end of the playing chapter */
  step('own chapters and the sleep timer by chapters');
  const ownEp = e2(2);
  const own = await call(A.d, 'chapters.set', ownEp.id, [[1, 'Main'], [0, '  Intro  '], [1.5, 'Too close'], [-3, 'Bad']]);
  assert.deepEqual(own.map((c) => [c.start, c.title, c.own]), [[0, 'Intro', true], [1, 'Main', true]]);
  assert.deepEqual((await call(A.d, 'eps.chapters', ownEp.id)).map((c) => c.title), ['Intro', 'Main']);
  const ownX = await call(A.d, 'eps.extras', ownEp.id);
  assert.equal(ownX.ownChapters, true);
  assert.deepEqual(await call(A.d, 'chapters.export', ownEp.id), { name: 'Test podcast 2 - Episode 2.2 (chapters).json', n: 2 });
  const chFile = JSON.parse(fs.readFileSync(path.join(dialogs, 'Test podcast 2 - Episode 2.2 (chapters).json'), 'utf8'));
  assert.deepEqual(chFile, { version: '1.2.0', chapters: [{ startTime: 0, title: 'Intro' }, { startTime: 1, title: 'Main' }] });
  fs.rmSync(path.join(dialogs, 'Test podcast 2 - Episode 2.2 (chapters).json'));
  await A.d.executeAsyncScript(`const done = arguments[0]; xcache.delete(${ownEp.id}); openPanel('chapters', ${ownEp.id}); setTimeout(done, 800);`);
  assert.deepEqual(await A.d.executeScript(`return [document.querySelectorAll('.ch-list .ch-edit').length, document.querySelectorAll('.ch-list .ch-del').length, !!document.querySelector('.ch-tools')]`), [2, 2, true]);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'own-chapters.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript('closePanel()');
  assert.deepEqual(await call(A.d, 'chapters.set', ownEp.id, []), []);
  assert.ok((await call(A.d, 'eps.chapters', ownEp.id)).every((c) => !c.own), 'the own chapters are gone');
  // the sleep timer: chapters at 0 and 1 s of a 2-second episode - 'end of chapter' pauses before the end of the episode
  await call(A.d, 'chapters.set', ownEp.id, [[0, 'Intro'], [1, 'Main']]);
  await A.d.executeAsyncScript(`const done = arguments[0]; xcache.delete(${ownEp.id}); (async () => {
    await playEpisode(${ownEp.id});
    for (let k = 0; k < 40 && !(state.chapters && state.chapters.length === 2); k++) await new Promise((r) => setTimeout(r, 100));
    // (the episode is only 2 seconds long: paused at its start while the timer is set, then played)
    media.pause(); media.currentTime = 0; setSleep('ch1'); await media.play(); done(); })();`);
  assert.equal(await A.d.executeScript('return state.sleep'), 'ch1');
  let slept = null;
  for (let k = 0; k < 40 && !slept; k++) { await sleep(100); slept = await A.d.executeScript('return media.paused && state.sleep === null ? { t: media.currentTime, ended: media.ended } : null'); }
  assert.ok(slept && !slept.ended && slept.t >= 0.6 && slept.t < 1.6, 'paused at the end of the chapter: ' + JSON.stringify(slept));
  // (the own chapters stay: device B of the sync test gets them)

  /* 5f14c. (since 3.5.5) release rhythm of a weekly podcast: kind, day, next expected episode, the line on its page */
  step('release rhythm');
  const r23 = await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f23.xml`);
  const rh = await call(A.d, 'shows.rhythm', r23.showId);
  assert.equal(rh.kind, 'weekly', JSON.stringify(rh));
  assert.equal(rh.state, 'active', JSON.stringify(rh));
  assert.equal(rh.last, MON0);
  assert.ok(Math.abs(rh.next - (MON0 + 7 * 864e5)) <= 3600e3, 'next Monday: ' + new Date(rh.next).toISOString());
  await A.d.executeAsyncScript(`const done = arguments[0]; go({ name: 'show', id: ${r23.showId} }).then(() => setTimeout(done, 800));`);
  const rhText = await A.d.executeScript(`return document.querySelector('.rhythm')?.textContent || ''`);
  assert.ok(rhText.startsWith('Weekly (') && rhText.includes('next episode expected:'), rhText);
  await call(A.d, 'shows.unsubscribe', r23.showId);

  /* 5f14c2. (since 3.5.6) the schedule a feed declares comes first ('according to the podcast'); a finished podcast; covers in sizes */
  step('declared schedule, covers in sizes');
  const r24 = await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f24.xml`);
  const rh24 = await call(A.d, 'shows.rhythm', r24.showId);
  assert.deepEqual([rh24.source, rh24.kind, rh24.label, rh24.state], ['feed', 'weekly', 'Every Monday', 'active'], JSON.stringify(rh24));
  assert.ok(Math.abs(rh24.next - (MON0 + 7 * 864e5)) <= 3600e3, 'next Monday: ' + new Date(rh24.next).toISOString());
  await A.d.executeAsyncScript(`const done = arguments[0]; go({ name: 'show', id: ${r24.showId} }).then(() => setTimeout(done, 800));`);
  const rh24Text = await A.d.executeScript(`return document.querySelector('.rhythm')?.textContent || ''`);
  assert.ok(rh24Text.startsWith('Weekly (') && rh24Text.includes('(according to the podcast)'), rh24Text);
  // (the lists: the smallest size of at least 480 pixels; the large cover for lock screen / CarPlay / Chromecast: at least 1000)
  const show24 = await call(A.d, 'shows.get', r24.showId);
  assert.equal(show24.image_url, `http://127.0.0.1:${port}/img/242.png`);
  const eps24 = await call(A.d, 'eps.range', { kind: 'show', showId: r24.showId }, 0, 10);
  assert.equal(eps24.length, 8);
  assert.equal((await call(A.d, 'eps.get', eps24[0].id)).art_big, `http://127.0.0.1:${port}/img/243.png`);
  const r25 = await call(A.d, 'shows.subscribe', `http://127.0.0.1:${port}/f25.xml`);
  const rh25 = await call(A.d, 'shows.rhythm', r25.showId);
  assert.deepEqual([rh25.source, rh25.state, rh25.next], ['feed', 'complete', 0], JSON.stringify(rh25));
  assert.ok((await A.d.executeScript(`return rhythmText(${JSON.stringify(rh25)})`)).startsWith('Finished'));
  await call(A.d, 'shows.unsubscribe', r25.showId);

  /* 5f14c3. (since 3.5.6) subtitles and the read-along view from the timed transcript of the playing episode */
  step('subtitles and read-along');
  const ep24 = eps24[0];
  await A.d.executeAsyncScript(`const done = arguments[0]; playEpisode(${ep24.id}).then(() => setTimeout(done, 1200));`);
  assert.equal(await A.d.executeScript('return subs.has'), true, 'the episode has a transcript');
  // (lines of at most 84 characters, each with its share of the section's time)
  const cueInfo = await A.d.executeAsyncScript(`const done = arguments[0]; loadTranscript(${ep24.id}).then((tr) => { const c = cuesOf(tr);
    done({ n: c.length, segs: tr.segments.length, max: Math.max(...c.map((x) => x.text.length)), ordered: c.every((x, i) => x.end >= x.start && (!i || x.start >= c[i - 1].start)) }); });`);
  assert.ok(cueInfo.n > cueInfo.segs && cueInfo.max <= 84 && cueInfo.ordered, JSON.stringify(cueInfo));
  await A.d.executeScript(`media.pause(); media.currentTime = 0.5; if (!subs.on) toggleSubs();`);
  let subText = '';
  for (let k = 0; k < 20 && !subText; k++) { await sleep(150); subText = await A.d.executeScript(`subsPaint(); return document.getElementById('stage-sub').textContent`); }
  assert.ok(subText.startsWith('and then we said that Garden'), subText);
  assert.equal(await A.d.executeScript(`return document.getElementById('stage-cc').getAttribute('aria-pressed')`), 'true');
  await A.d.executeAsyncScript(`const done = arguments[0]; openReadAlong().then(() => setTimeout(done, 300));`);
  // (the current line large, with the speaker above it)
  assert.deepEqual(await A.d.executeScript(`const c = document.querySelector('.readalong .ra-line.cur');
    return [c?.querySelector('.ra-sp')?.textContent, c && [...c.childNodes].filter((n) => n.nodeType === 3).map((n) => n.textContent).join('')]`), ['Host', subText]);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'readalong.png'), await A.d.takeScreenshot(), 'base64');
  // A+ makes it larger (setting subSize), a click on the next line moves there
  await A.d.executeScript(`document.querySelector('.readalong .ra-big').click()`);
  await sleep(300);
  assert.equal((await call(A.d, 'settings.get')).subSize, 'l');
  // (the test audio is only about two seconds long: the player goes as far as it can)
  await A.d.executeAsyncScript(`const done = arguments[0]; media.play().catch(() => {}).then(() => { document.querySelector('.readalong .ra-line.cur + .ra-line').click(); media.pause(); setTimeout(done, 300); });`);
  assert.ok(await A.d.executeScript(`return media.currentTime > 0.6`), 'a click on the next line');
  await A.d.executeScript(fs.readFileSync(path.join(root, 'node_modules', 'axe-core', 'axe.min.js'), 'utf8') + '\n;return true');
  const raIssues = await A.d.executeAsyncScript(`const done = arguments[arguments.length - 1];
    axe.run(document.querySelector('.readalong'), { rules: { 'color-contrast': { enabled: false } } }).then((r) => done(r.violations.filter((v) => v.impact === 'serious' || v.impact === 'critical').map((v) => v.id + ': ' + v.nodes.slice(0, 3).map((n) => n.target.join(' ')).join(' | ')))).catch((e) => done(['axe error ' + e]));`);
  assert.deepEqual(raIssues, [], 'read-along view: ' + raIssues.join(', '));
  await A.d.executeScript(`document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))`);
  assert.equal(await A.d.executeScript('return !!document.querySelector(".readalong") || !!ra'), false, 'Escape closes it');
  await A.d.executeAsyncScript(`const done = arguments[0]; toggleSubs(); saveSetting({ subSize: 'm' }).then(subsStyle).then(() => done());`);
  assert.equal(await A.d.executeScript(`return document.getElementById('stage-sub').classList.contains('hidden')`), true);

  /* 5f14c4. (since 3.5.6, both off by default) the automatic sleep timer in a time window (with 'Cancel'); Up Next downloaded ahead */
  step('automatic sleep timer, Up Next downloaded ahead');
  const def356 = await call(A.d, 'settings.get');
  assert.deepEqual([def356.autoSleep, def356.qDlOn, def356.qDlN, def356.qDlWifi], [false, false, 3, true]);
  await A.d.executeAsyncScript(`const done = arguments[0]; const hm = (d) => String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0');
    saveSetting({ autoSleep: true, autoSleepFrom: hm(new Date(Date.now() - 3600e3)), autoSleepTo: hm(new Date(Date.now() + 3600e3)), sleepLast: 45 })
      .then(() => { setSleep(null, true); media.pause(); return media.play(); }).catch(() => {}).then(() => setTimeout(done, 400));`);
  assert.deepEqual(await A.d.executeScript(`return [state.sleep, document.querySelector('.auto-sleep span:nth-of-type(2)')?.textContent]`), [45, 'Sleep timer started automatically: 45 minutes']);
  await A.d.executeScript(`document.querySelector('.auto-sleep button').click()`);
  assert.deepEqual(await A.d.executeScript(`return [state.sleep, autoSleepSkip > Date.now(), !!document.querySelector('.auto-sleep')]`), [null, true, false]);
  // cancelled: not again in this window
  await A.d.executeAsyncScript(`const done = arguments[0]; media.pause(); media.play().catch(() => {}).then(() => setTimeout(done, 300));`);
  assert.equal(await A.d.executeScript('return state.sleep'), null);
  // the menu remembers the chosen timer
  await A.d.executeAsyncScript(`const done = arguments[0]; media.pause(); chooseSleep('end'); setTimeout(done, 300);`);
  assert.equal((await call(A.d, 'settings.get')).sleepLast, 'end');
  await A.d.executeAsyncScript(`const done = arguments[0]; setSleep(null, true); saveSetting({ autoSleep: false }).then(() => done());`);
  // Up Next: the first two episodes are downloaded by themselves, the third is not
  await call(A.d, 'settings.set', { qDlOn: true, qDlN: 2, qDlWifi: false });
  for (const e of [eps24[3], eps24[2], eps24[1]]) await call(A.d, 'queue.add', e.id, true);
  let pre = [];
  for (let k = 0; k < 60; k++) {
    await sleep(250);
    pre = await Promise.all([1, 2, 3].map(async (i) => (await call(A.d, 'eps.get', eps24[i].id)).dl_state || ''));
    if (pre[0] === 'done' && pre[1] === 'done') break;
  }
  assert.deepEqual(pre, ['done', 'done', ''], 'the first two of Up Next');
  await call(A.d, 'settings.set', { qDlOn: false });
  for (const i of [1, 2, 3]) { await call(A.d, 'queue.remove', eps24[i].id); if (i < 3) await call(A.d, 'dl.remove', eps24[i].id); }
  await A.d.executeScript('media.pause()');
  await call(A.d, 'shows.unsubscribe', r24.showId);

  /* 5f14d. (since 3.5.5) reminders 'Listen later': the menu, the list in 'Saved', a due reminder (bar with 'Play'), removing; picture
     in picture (WebKitGTK has none: no button); quick actions (none waiting on the desktop) */
  step('reminders, picture in picture, quick actions');
  await A.d.executeScript(`epMenu(${JSON.stringify(ownEp)}, 200, 200)`);
  assert.ok(await A.d.executeScript(`return [...document.querySelectorAll('.popup button, .menu button, [role=menuitem]')].some((b) => b.textContent.includes('Listen later'))`), 'menu entry');
  await A.d.executeScript('closeOverlay(); document.querySelectorAll(".popup, .menu").forEach((m) => m.remove())');
  const remAt = Date.now() + 3 * 3600e3;
  await A.d.executeAsyncScript(`const done = arguments[0]; setReminder(${ownEp.id}, ${remAt}).then(() => done())`);
  assert.deepEqual((await call(A.d, 'remind.list')).map((r) => [r.id, r.at]), [[ownEp.id, remAt]]);
  await A.d.executeAsyncScript(`const done = arguments[0]; go({ name: 'saved' }).then(() => setTimeout(done, 600));`);
  assert.equal(await A.d.executeScript(`return document.querySelectorAll('.rem-list .rem-row').length`), 1);
  // due in a moment: the check (every 2 s in the test) sends it - a bar with 'Play', and the reminder is gone
  await call(A.d, 'remind.set', ownEp.id, Date.now() + 1500);
  let bar = null;
  for (let k = 0; k < 40 && !bar; k++) { await sleep(250); bar = await A.d.executeScript(`const b = document.querySelector('#rem-bars .rem-bar'); return b ? b.querySelector('.rt').textContent : null`); }
  assert.equal(bar, ownEp.title);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'reminder.png'), await A.d.takeScreenshot(), 'base64');
  assert.deepEqual(await call(A.d, 'remind.list'), []);
  await A.d.executeScript(`document.querySelectorAll('#rem-bars .rem-bar').forEach((b) => b.remove())`);
  await call(A.d, 'remind.set', ownEp.id, remAt);
  await call(A.d, 'remind.clear', ownEp.id);
  assert.deepEqual(await call(A.d, 'remind.list'), []);
  assert.equal(await A.d.executeScript(`return !!document.querySelector('#stage-pip')`), false, 'no picture in picture in WebKitGTK');
  assert.equal(await call(A.d, 'shortcutTake'), '');

  /* 5f15. own clips (since 3.5.2, clips.rs): a part of a WAV episode becomes a WAV file (MP3 cutting: see the unit tests); the window */
  step('own clips');
  const clipName = 'Test podcast 2 - Episode 2.1 (0-00).wav';
  assert.deepEqual(await call(A.d, 'clips.export', e2(1).id, 0.5, 1.5), { name: clipName });
  const clipWav = fs.readFileSync(path.join(dialogs, clipName));
  assert.equal(clipWav.toString('latin1', 0, 4) + clipWav.toString('latin1', 8, 12), 'RIFFWAVE');
  assert.equal(clipWav.readUInt32LE(24), 8000, 'sample rate');
  assert.ok(Math.abs(clipWav.readUInt32LE(40) / 2 / 8000 - 1) < 0.1, 'about 1 second: ' + clipWav.readUInt32LE(40));
  assert.deepEqual(await call(A.d, 'clips.export', e2(1).id, 1.5, 0.5), { error: 'range' });
  assert.deepEqual(await call(A.d, 'clips.export', e2(1).id, 0, 700), { error: 'range' });
  fs.rmSync(path.join(dialogs, clipName));
  const clipEp = await call(A.d, 'eps.get', e2(1).id);
  await A.d.executeScript(`openClip(${JSON.stringify(clipEp)})`);
  await A.d.executeScript(`const [a, b] = document.querySelectorAll('.clip-t'); a.value = '0:01'; b.value = '0:00'; b.dispatchEvent(new Event('input'))`);
  assert.equal(await A.d.executeScript(`return document.querySelector('.clip-info').textContent`), 'The end must come after the start.');
  await A.d.executeScript(`const [a, b] = document.querySelectorAll('.clip-t'); a.value = '0'; b.value = '1,5'; b.dispatchEvent(new Event('input'))`);
  assert.deepEqual(await A.d.executeScript(`return [document.querySelector('.clip-info').textContent, document.querySelector('.clip-sheet .btns .btn:not(.sec)').disabled]`), ['Length: 0:01', false]);
  if (process.env.E2E_SHOTS) fs.writeFileSync(path.join(process.env.E2E_SHOTS, 'clip.png'), await A.d.takeScreenshot(), 'base64');
  await A.d.executeScript(`document.querySelector('.clip-sheet .btns .btn:not(.sec)').click()`);
  for (let k = 0; k < 30 && !fs.existsSync(path.join(dialogs, clipName)); k++) await sleep(200);
  assert.ok(fs.existsSync(path.join(dialogs, clipName)), 'saved from the window');
  assert.equal(await A.d.executeScript(`return !!document.querySelector('.clip-sheet')`), false, 'window closed');
  fs.rmSync(path.join(dialogs, clipName));
  // (the podcast of the import goes again: device B of the sync test expects two subscriptions)
  await call(A.d, 'shows.unsubscribe', planShow.id);

  /* 5g. accessibility (a11y.js): automatic check of every view, the settings, a menu and a window with axe-core; then real key presses */
  step('accessibility: automatic check (axe-core)');
  await A.d.executeScript(fs.readFileSync(path.join(root, 'node_modules', 'axe-core', 'axe.min.js'), 'utf8') + '\n;return true');
  // only 'serious' and 'critical' findings count; contrast is checked separately below (higher contrast is a setting, off by default)
  const axeRun = (ctx, rules) => A.d.executeAsyncScript(`const done = arguments[arguments.length - 1];
    axe.run(${ctx}, ${JSON.stringify(rules)}).then((r) => done(r.violations.filter((v) => v.impact === 'serious' || v.impact === 'critical')
      .map((v) => v.id + ': ' + v.nodes.slice(0, 4).map((n) => n.target.join(' ') + (n.failureSummary ? ' [' + n.failureSummary.split('\\n').slice(1, 2).join('') + ']' : '')).join(' | ')))).catch((e) => done(['axe error ' + e]));`);
  const noContrast = { rules: { 'color-contrast': { enabled: false } } };
  const views = await A.d.executeScript('return [...document.querySelectorAll(".nav-i")].map((b) => b.dataset.nav)');
  const axeIssues = [];
  for (const v of [...views.map((name) => ({ name })), { name: 'show', id: ep.show_id }, { name: 'show', id: r9.showId }, { name: 'show', id: r10.showId }, { name: 'playlist', id: smartId }]) {
    await goView(v);
    for (const x of await axeRun('document', noContrast)) axeIssues.push(v.name + ' > ' + x);
  }
  // the settings window with every tab, a context menu, the window of an episode
  await A.d.executeAsyncScript('const done = arguments[0]; openSettings().then(() => setTimeout(done, 300));');
  for (const tab of await A.d.executeScript('return [...document.querySelectorAll(".sheet.set [role=tab]")].map((b) => b.id)')) {
    await A.d.executeScript(`document.getElementById('${tab}').click()`);
    for (const x of await axeRun('document', noContrast)) axeIssues.push(tab + ' > ' + x);
  }
  await A.d.executeScript(`closeOverlay(); epMenu(state.ep || { id: ${ep.id}, show_id: ${ep.show_id} }, 100, 100)`);
  for (const x of await axeRun('document', noContrast)) axeIssues.push('menu > ' + x);
  await A.d.executeAsyncScript(`const done = arguments[0]; closeOverlay(); openEpisode(${ep.id}).then(() => setTimeout(done, 300));`);
  for (const x of await axeRun('document', noContrast)) axeIssues.push('episode window > ' + x);
  // the menus 'Rate' and 'Add new episodes to Up Next'
  await A.d.executeScript(`closeOverlay(); ratePicker({ id: ${e2(1).id}, rating: 4 }, 100, 100)`);
  for (const x of await axeRun('document', noContrast)) axeIssues.push('rate menu > ' + x);
  await A.d.executeScript(`closeOverlay(); autoQueuePicker({ id: ${r2.showId}, title: 'x', auto_queue: 0 }, 100, 100)`);
  for (const x of await axeRun('document', noContrast)) axeIssues.push('auto queue menu > ' + x);
  // the windows 'Groups of …' and 'Manage groups', the note window of the context menu
  await A.d.executeScript(`closeOverlay(); openGroupPicker(state.shows.find((x) => x.id === ${r2.showId}))`);
  for (const x of await axeRun('document', noContrast)) axeIssues.push('groups window > ' + x);
  await A.d.executeScript(`closeOverlay(); openGroupManager()`);
  for (const x of await axeRun('document', noContrast)) axeIssues.push('manage groups > ' + x);
  await A.d.executeScript(`closeOverlay(); editNote({ id: ${e2(1).id} })`);
  await sleep(300);
  for (const x of await axeRun('document', noContrast)) axeIssues.push('note window > ' + x);
  // the editor of smart playlists, with a rule of every kind
  await A.d.executeAsyncScript(`const done = arguments[0]; closeOverlay(); openSmartEditor(null).then(() => {
    const add = document.querySelector('.sheet.smart .sm-add');
    for (const k of SMART_KINDS.slice(1)) { add.click(); const s = [...document.querySelectorAll('.sheet.smart .sm-rule')].pop().querySelector('select'); s.value = k; s.dispatchEvent(new Event('change')); }
    setTimeout(done, 400); });`);
  assert.equal(await A.d.executeScript(`return document.querySelectorAll('.sheet.smart .sm-rule').length`), 13, 'a rule of every kind');
  for (const x of await axeRun('document', noContrast)) axeIssues.push('smart playlist editor > ' + x);
  await A.d.executeScript('closeOverlay()');
  // higher contrast: the main views reach the contrast of WCAG AA (light and dark are checked by the theme of the test machine)
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ a11yContrast: true }).then(() => { applyA11y(); done(); });`);
  for (const v of [{ name: 'shows' }, { name: 'show', id: ep.show_id }, { name: 'nowplaying' }]) {
    await goView(v);
    for (const x of await axeRun('document', { runOnly: ['color-contrast'] })) axeIssues.push('contrast ' + v.name + ' > ' + x);
  }
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ a11yContrast: false }).then(() => { applyA11y(); done(); });`);
  assert.deepEqual(axeIssues, [], 'accessibility findings:\n' + axeIssues.join('\n'));
  await call(A.d, 'playlists.delete', smartId);
  for (const n of [1, 2, 3]) await call(A.d, 'eps.setRating', e2(n).id, 0);
  for (const n of [1, 2]) await call(A.d, 'eps.setNote', e2(n).id, '');
  await call(A.d, 'groups.delete', 'Kids');
  await A.d.executeAsyncScript('const done = arguments[0]; loadShows().then(done);');

  step('accessibility: keyboard');
  const keys = (...k) => A.d.actions().sendKeys(...k).perform();
  const active = () => A.d.executeScript('const a = document.activeElement; return { tag: a.tagName, role: a.getAttribute("role"), row: a.closest(".ep") ? +a.closest(".ep").dataset.ep : null, menu: !!a.closest("[role=menu]"), overlay: overlay.contains(a), text: (a.getAttribute("aria-label") || a.textContent || "").slice(0, 60) }');
  await goView({ name: 'show', id: ep.show_id });
  const rows = await A.d.executeScript('return [...document.querySelectorAll("#main .ep[data-ep]")].map((r) => +r.dataset.ep)');
  assert.ok(rows.length >= 2, 'episode rows: ' + rows);
  await A.d.executeScript(`document.querySelector('#main .ep[data-ep="${rows[0]}"] [role=button]').focus()`);
  await keys(Key.ARROW_DOWN);
  assert.equal((await active()).row, rows[1], 'arrow down: next row');
  await keys(Key.ARROW_UP);
  assert.equal((await active()).row, rows[0], 'arrow up: back');
  // context menu with Shift+F10: the first entry has the focus, arrow down moves, Esc closes and gives the focus back to the row
  await A.d.actions().keyDown(Key.SHIFT).sendKeys(Key.F10).keyUp(Key.SHIFT).perform();
  await sleep(150);
  let ac = await active();
  assert.ok(ac.menu && ac.role === 'menuitem', 'menu open with the focus: ' + JSON.stringify(ac));
  await keys(Key.ARROW_DOWN);
  assert.ok((await active()).menu, 'still in the menu');
  await keys(Key.ESCAPE);
  await sleep(150);
  ac = await active();
  assert.ok(!ac.menu && ac.row === rows[0], 'focus back on the row: ' + JSON.stringify(ac));
  // Enter on the cover plays the episode
  await keys(Key.ENTER);
  let playing = null;
  for (let k = 0; k < 20 && playing !== rows[0]; k++) { await sleep(150); playing = await A.d.executeScript('return state.ep && state.ep.id'); }
  assert.equal(playing, rows[0], 'Enter plays');
  await A.d.executeScript('media.pause()');
  // windows: Tab stays inside, Esc closes
  await A.d.executeAsyncScript('const done = arguments[0]; openSettings().then(() => setTimeout(done, 300));');
  for (let k = 0; k < 40; k++) await keys(Key.TAB);
  assert.ok((await active()).overlay, 'Tab stays inside the settings');
  assert.equal(await A.d.executeScript('return document.getElementById("app").inert'), true, 'the rest of the window is inert');
  await keys(Key.ESCAPE);
  await sleep(150);
  assert.equal(await A.d.executeScript('return overlay.childElementCount + "," + document.getElementById("app").inert'), '0,false');
  // the live region announces messages; F6 goes to the next area
  await A.d.executeScript('toast("Hello screen reader")');
  await sleep(200);
  assert.equal(await A.d.executeScript('return document.querySelector(".sr-only[role=status]").textContent'), 'Hello screen reader');
  await A.d.executeScript('document.querySelector(".nav-i").focus()');
  await keys(Key.F6);
  assert.ok(await A.d.executeScript('return document.getElementById("main").contains(document.activeElement)'), 'F6: content');
  await keys(Key.F6);
  assert.ok(await A.d.executeScript('return document.getElementById("player").contains(document.activeElement)'), 'F6: player');
  // the settings of the tab 'Accessibility' are off by default and switch the classes
  const a11yDefaults = await call(A.d, 'settings.get');
  assert.deepEqual([a11yDefaults.fontScale, a11yDefaults.a11yFocus, a11yDefaults.a11yContrast, a11yDefaults.a11yIcons, a11yDefaults.a11yMotion, a11yDefaults.toastLong], [100, false, false, false, false, false]);
  assert.equal(await A.d.executeScript('return document.documentElement.className.includes("a11y-")'), false, 'nothing switched on');
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ a11yIcons: true, a11yMotion: true, a11yFocus: true, fontScale: 125 }).then(() => { applyA11y(); done(); });`);
  assert.equal(await A.d.executeScript('const c = document.documentElement.classList; return [c.contains("a11y-icons"), c.contains("a11y-motion"), c.contains("a11y-focus"), scrollMode()].join()'), 'true,true,true,auto');
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ a11yIcons: false, a11yMotion: false, a11yFocus: false, fontScale: 100 }).then(() => { applyA11y(); done(); });`);
  assert.equal(await A.d.executeScript('return keysSection().querySelectorAll(".key-btn").length'), 32, 'with the keys of the areas');

  step('sound: loudness and voices through Web Audio');
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ audioLevel: true, voiceBoost: true }).then(() => { soundApply(); done(); });`);
  const snd = await A.d.executeAsyncScript(`const done = arguments[0];
    playEpisode(${eps[2].id}, { autostart: false }).then(() => {
      const fin = () => done({ graph: !!sound.src, nodes: sound.nodes.length, co: media.crossOrigin, src: media.src, dur: media.duration, err: media.error && media.error.code });
      if (media.readyState >= 1) fin(); else { media.addEventListener('loadedmetadata', fin, { once: true }); media.addEventListener('error', fin, { once: true }); setTimeout(fin, 8000); }
    });`);
  assert.ok(snd.graph && snd.nodes === 6 && snd.co === 'anonymous', 'audio graph built: ' + JSON.stringify(snd));
  assert.ok(snd.src.includes('/s/' + eps[2].id) && !snd.err && Math.abs(snd.dur - 2) < 0.1, 'stream through the media server with CORS: ' + JSON.stringify(snd));
  await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ audioLevel: false, voiceBoost: false }).then(() => { soundApply(); done(); });`);
  assert.equal(await A.d.executeScript('return sound.nodes.length'), 0, 'both off: the sound goes straight through');

  step('sleep timer fade');
  const fade = await A.d.executeAsyncScript(`const done = arguments[0]; saveSetting({ sleepFade: true }).then(() => {
    setSleep(1, true); // (1 minute = the whole timer is the fade)
    setTimeout(() => {
      const bar = !!document.querySelector('.sleep-fade'), vol = media.volume;
      document.querySelector('.sleep-fade button').click();
      const left = sleepEnd - Date.now(), after = !!document.querySelector('.sleep-fade'), vol2 = media.volume;
      setSleep(null, true);
      done({ bar, vol, left, after, vol2, slider: +el.vol.value });
    }, 600);
  });`);
  assert.ok(fade.bar && fade.vol < fade.slider, 'fading: ' + JSON.stringify(fade));
  assert.ok(!fade.after && fade.vol2 === fade.slider && fade.left > 5 * 60e3 - 5000, 'extended by 5 minutes: ' + JSON.stringify(fade));
  // (the bookmark step played the episode at 1 s: its position for the sync test below)
  await call(A.d, 'eps.progress', ep.id, 1.5, 2);
  /* 5h. backup and restore (backup.rs): a backup in the backup folder, changes afterwards, restore brings the state of the backup back */
  step('backup and restore');
  const bk = await call(A.d, 'backup.now');
  assert.ok(/^Podcasts-Backup-.*\.podcastsbackup$/.test(bk.name), 'backup name: ' + bk.name);
  const bkList = await call(A.d, 'backup.list');
  assert.ok(bkList.list.some((x) => x.name === bk.name && x.size > 1000), 'backup listed: ' + JSON.stringify(bkList.list));
  // no passwords in the file (the private feeds' password 'secret' would be stored base64-encoded as c2VjcmV0 without a key store)
  const raw = zlib.gunzipSync(fs.readFileSync(path.join(bkList.folder, bk.name)));
  const head = JSON.parse(raw.subarray(0, raw.indexOf(10)).toString());
  assert.equal(head.format, 'mediaverse-podcasts-backup');
  assert.ok(!('wpSecret' in head.settings) && !('syncDir' in head.settings) && !('deviceId' in head.settings), 'no sync settings in the backup');
  assert.ok(!raw.includes('c2VjcmV0') && !raw.includes('Basic '), 'no passwords in the backup');
  const authBefore = (await call(A.d, 'auth.shows')).sort();
  const skipBefore = (await call(A.d, 'settings.get')).skipBack;
  // changes after the backup
  const tmpList = await call(A.d, 'playlists.create', 'Temporary list');
  await call(A.d, 'settings.set', { skipBack: skipBefore === 45 ? 30 : 45 });
  assert.equal((await call(A.d, 'playlists.list')).length, 2);
  // a file that is no backup is refused
  await assert.rejects(call(A.d, 'backup.open', 'nothing.podcastsbackup'), /BAD_BACKUP/);
  const meta = await call(A.d, 'backup.open', bk.name);
  assert.ok(meta.shows >= 1 && meta.created > 0 && !meta.settings, 'description: ' + JSON.stringify(meta));
  await call(A.d, 'backup.restore');
  assert.deepEqual((await call(A.d, 'playlists.list')).map((x) => x.name), ['My list'], 'playlist made after the backup is gone');
  assert.ok(!(await call(A.d, 'playlists.list')).some((x) => x.id === tmpList));
  assert.equal((await call(A.d, 'settings.get')).skipBack, skipBefore, 'setting of the backup');
  assert.equal((await call(A.d, 'settings.get')).syncDir, syncDir, 'synchronisation folder of this device kept');
  assert.deepEqual((await call(A.d, 'auth.shows')).sort(), authBefore, 'logins of this device kept');
  assert.equal((await call(A.d, 'eps.get', ep.id)).dl_state, 'done', 'downloaded file found again');
  assert.equal((await call(A.d, 'bookmarks.count')), 2);
  // the UI loads anew (as after a restore in the settings)
  await A.d.executeScript('location.reload()');
  await sleep(500);
  await A.d.wait(async () => A.d.executeScript('return !!(window.podcasts && document.querySelector("#main").children.length)'), 20000);
  await A.d.executeScript(`window.__errors = []; addEventListener('error', (e) => __errors.push(String(e.message)));`);
  await sleep(1000);

  const errs = await A.d.executeScript('return window.__errors');
  assert.deepEqual(errs, [], 'no errors on the page');

  /* 6. folder sync: A quits (writes its sync file), B starts with the same folder */
  step('sync: device A writes');
  await sleep(6000); // (one round of the sync engine after the changes)
  await A.quit(); A = null;
  const files = fs.readdirSync(syncDir);
  assert.ok(files.some((f) => f.endsWith('.json.gz') || f.endsWith('.json')), 'sync file written: ' + files.join(', '));
  step('sync: device B reads');
  B = await launch('b', { syncDir });
  let bShows = [];
  for (let k = 0; k < 40 && bShows.length < 2; k++) { await sleep(500); bShows = await call(B.d, 'shows.list'); }
  assert.equal(bShows.length, 2, 'device B has the subscriptions of A');
  const bList = await call(B.d, 'eps.range', { kind: 'latest' }, 0, 10);
  const bEp = await call(B.d, 'eps.get', bList.find((e) => e.title === ep.title).id);
  assert.ok(bEp && bEp.position >= 1.4, 'device B has the playback position of A: ' + JSON.stringify(bEp && bEp.position));
  let bBms = [];
  for (let k = 0; k < 20 && bBms.length < 2; k++) { bBms = await call(B.d, 'bookmarks.list', ''); if (bBms.length < 2) await sleep(500); }
  assert.deepEqual(bBms.map((b) => b.note).sort(), ['Great quote', 'Second note'], 'device B has the bookmarks of A (without the deleted one)');
  // (since 3.5.5) the own chapters of A
  const bOwnId = (await call(B.d, 'eps.range', { kind: 'latest' }, 0, 20)).find((e) => e.title === 'Episode 2.2');
  let bOwn = [];
  for (let k = 0; k < 20 && bOwnId && !bOwn.length; k++) { bOwn = (await call(B.d, 'eps.chapters', bOwnId.id)).filter((c) => c.own); if (!bOwn.length) await sleep(500); }
  assert.deepEqual(bOwn.map((c) => [c.start, c.title]), [[0, 'Intro'], [1, 'Main']], 'device B has the own chapters of A');
  console.log('\nAll end-to-end tests passed.');
} catch (e) {
  console.error('\nFAILED:', e);
  process.exitCode = 1;
} finally {
  if (A) await A.quit();
  if (B) await B.quit();
  server.close();
  if (!process.env.KEEP_E2E) fs.rmSync(tmp, { recursive: true, force: true });
}
