// AUTEVICO Mediaverse Podcasts - user interface (runs in the WebView of the main window, page ui/index.html).
// The file is divided into sections:
//   Helpers · Language · Virtual list · State · Navigation · Episode row · Menus · Show filter · Views · Player · Queue ·
//   Events from the core · Sidebar buttons · OPML import/export · Search · Add a feed · Podcast information · Statistics · Settings · Initialisation
// There is no framework: the UI is built from DOM elements with the small function h(). All data comes via
// window.podcasts (bridge.js) from the program core (Rust, src-tauri/src). Texts are not in the code but in the translation files i18n-a.js / i18n-b.js / i18n-c.js and
// are retrieved with t('key').
'use strict';
const routeName = () => { try { return state.route.name; } catch { return 'start'; } };
// Long tasks of the UI (over 200 ms) go into the performance log of the core (see 'app:perf' in commands.rs; only in debug builds)
try {
  new PerformanceObserver((list) => {
    for (const en of list.getEntries()) if (en.duration > 200) window.podcasts.perf(routeName(), en.duration).catch(() => {});
  }).observe({ type: 'longtask', buffered: true });
} catch { /* not supported */ }
// Start-up times of the UI (sent to the core at the end of init, see 'app:startup' in commands.rs; it also starts the work of the start)
const UI_MARKS = [['ui script', Date.now()]];
// Interface to the program core (see bridge.js)
const api = window.podcasts;
// Shorthand for document.querySelector
const $ = (s, r = document) => r.querySelector(s);
// On macOS there is a title bar with embedded window buttons: the class 'mac' makes room for it (see styles.css)
if (api.platform === 'darwin') document.documentElement.classList.add('mac');
// Phones and tablets (Android, iOS): the class 'mobile' switches styles.css to the touch layout (sidebar as a drawer, two-line player)
const MOBILE = api.platform === 'android' || api.platform === 'ios';
if (MOBILE) document.documentElement.classList.add('mobile');

/* ================= Helpers ================= */
// h(): creates a DOM element. props: class, html (innerHTML), on<event> (event function), otherwise attributes (false/null are skipped).
// Children can be texts, elements or (nested) lists; null/false are skipped.
function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  if (props) for (const [k, v] of Object.entries(props)) {
    if (v == null || v === false) continue;
    if (k === 'class') el.className = v;
    else if (k === 'html') el.innerHTML = v;
    else if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else el.setAttribute(k, v === true ? '' : v);
  }
  for (const kid of kids.flat()) if (kid != null && kid !== false) el.append(kid.nodeType ? kid : document.createTextNode(kid));
  // Accessibility (see a11y.js): an element that is not a control but reacts to a click acts as a button - reachable with Tab and
  // announced as a button by screen readers; Enter/Space click it. If it contains controls itself (e.g. a bookmark row with its edit
  // buttons), it cannot be a button (no buttons inside buttons): it becomes a named group that Enter/Space still click (data-act).
  if (props && props.onclick && !props.role && !/^(button|a|input|select|textarea|label|summary|option)$/.test(tag)) {
    if (el.querySelector('button, a[href], input, select, textarea, [tabindex]')) {
      el.setAttribute('role', 'group'); el.dataset.act = '';
      if (props.title && !props['aria-label']) el.setAttribute('aria-label', props.title);
    } else el.setAttribute('role', 'button');
    if (props.tabindex == null) el.tabIndex = 0;
  }
  return el;
}
// Accessibility helpers (see a11y.js): ariaL() gives an element a name for screen readers; actAs() makes it act as a button (role and
// Tab stop) only while it has something to do - an empty title line of the player is no button
const ariaL = (x, label) => { x.setAttribute('aria-label', label); return x; };
const actAs = (x, on) => { if (on) { x.setAttribute('role', 'button'); x.tabIndex = 0; } else { x.removeAttribute('role'); x.removeAttribute('tabindex'); } };
// Common SVG line attributes of the icons (outlines in the text color)
const S = 'fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"';
// Icon collection (SVG paths in a 24x24 grid); an icon is inserted with icon()/ic()/setIcon()
const ICONS = {
  play: '<path fill="currentColor" d="M8 5.5v13a1 1 0 0 0 1.5.86l11-6.5a1 1 0 0 0 0-1.72l-11-6.5A1 1 0 0 0 8 5.5z"/>',
  pause: '<path fill="currentColor" d="M7 5h3.5v14H7zM13.5 5H17v14h-3.5z"/>',
  home: `<path ${S} d="M4 11l8-7 8 7v8a1 1 0 0 1-1 1h-4v-6H9v6H5a1 1 0 0 1-1-1z"/>`,
  compass: `<circle ${S} cx="12" cy="12" r="9"/><path ${S} d="M15.5 8.5l-2 5-5 2 2-5z"/>`,
  shows: `<rect ${S} x="3.5" y="3.5" width="7" height="7" rx="1.5"/><rect ${S} x="13.5" y="3.5" width="7" height="7" rx="1.5"/><rect ${S} x="3.5" y="13.5" width="7" height="7" rx="1.5"/><rect ${S} x="13.5" y="13.5" width="7" height="7" rx="1.5"/>`,
  clock: `<circle ${S} cx="12" cy="12" r="9"/><path ${S} d="M12 7v5l3 2"/>`,
  history: `<path ${S} d="M4.5 13A7.5 7.5 0 1 0 6.2 6.9"/><path ${S} d="M3.5 4.5V8.5h4"/><path ${S} d="M12 8v4.2l2.8 1.8"/>`,
  review: `<path ${S} d="M11 3.5l1.9 5.1 5.1 1.9-5.1 1.9L11 17.5l-1.9-5.1L4 10.5l5.1-1.9z"/><path ${S} d="M18.5 15l.8 2 2 .8-2 .8-.8 2-.8-2-2-.8 2-.8z"/>`,
  download: `<path ${S} d="M12 4v11m0 0l-4-4m4 4l4-4M5 19h14"/>`,
  check: `<path ${S} d="M5 12.5l4.5 4.5L19 7.5"/>`,
  bookmark: `<path ${S} d="M6 4h12v16l-6-4-6 4z"/>`,
  // Bookmark (a marked place in an episode): a flag
  flag: `<path ${S} d="M5 21V4m0 0h12l-2.5 4.5L17 13H5"/>`,
  share: `<path ${S} d="M12 15V3m0 0l-4 4m4-4l4 4M5 12v7a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-7"/>`,
  keyboard: `<rect ${S} x="2.5" y="6" width="19" height="12" rx="2"/><path ${S} d="M6 10h.01M9.5 10h.01M13 10h.01M16.5 10h.01M7.5 14h9"/>`,
  // Login of a private feed: a padlock
  lock: `<rect ${S} x="5" y="11" width="14" height="9" rx="2"/><path ${S} d="M8 11V8a4 4 0 0 1 8 0v3"/>`,
  queue: `<path ${S} d="M4 7h12M4 12h12M4 17h7M18 14v6m-3-3h6"/>`,
  // Downloaded episode: filled circle with a down arrow (clearly different from the check mark of played episodes)
  dldone: '<circle cx="12" cy="12" r="9.5" fill="currentColor"/><path d="M12 7v8m0 0l-3.5-3.5M12 15l3.5-3.5" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>',
  pin: `<path ${S} d="M9 4h6l-1 5 3 4H7l3-4zM12 13v7"/>`,
  more: '<circle cx="5" cy="12" r="1.8" fill="currentColor"/><circle cx="12" cy="12" r="1.8" fill="currentColor"/><circle cx="19" cy="12" r="1.8" fill="currentColor"/>',
  search: `<circle ${S} cx="11" cy="11" r="6.5"/><path ${S} d="M16 16l4.5 4.5"/>`,
  moon: `<path ${S} d="M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z"/>`,
  video: `<rect ${S} x="3" y="6" width="13" height="12" rx="2"/><path ${S} d="M16 10.5l5-3v9l-5-3"/>`,
  // picture in picture (since 3.5.5): a screen with a small filled window in its corner
  pip: `<rect ${S} x="3" y="5" width="18" height="14" rx="2"/><rect x="12" y="12" width="7" height="5" rx="1" fill="currentColor"/>`,
  expand: `<path ${S} d="M14 4h6v6M10 20H4v-6M20 4l-7 7M4 20l7-7"/>`,
  shrink: `<path ${S} d="M20 10h-6V4M4 14h6v6M14 10l7-7M10 14l-7 7"/>`,
  full: `<path ${S} d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>`,
  mini: `<rect ${S} x="3" y="5" width="18" height="14" rx="2"/><rect fill="currentColor" x="12" y="12" width="7" height="5" rx="1"/>`,
  close: `<path ${S} d="M6 6l12 12M18 6L6 18"/>`,
  // eye crossed out ('Don't show again')
  hide: `<path ${S} d="M3 12s3.5-6.5 9-6.5 9 6.5 9 6.5-3.5 6.5-9 6.5S3 12 3 12z"/><circle ${S} cx="12" cy="12" r="2.8"/><path ${S} d="M4 4l16 16"/>`,
  chapters: `<path ${S} d="M9 6h11M9 12h11M9 18h11"/><circle fill="currentColor" cx="4.5" cy="6" r="1.5"/><circle fill="currentColor" cx="4.5" cy="12" r="1.5"/><circle fill="currentColor" cx="4.5" cy="18" r="1.5"/>`,
  transcript: `<path ${S} d="M5 4h14a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1h-8l-4 3.5V17H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1z"/><path ${S} d="M8 8.5h8M8 12.5h5"/>`,
  nowplaying: `<path ${S} d="M5 10v4M9 6v12M13 9v6M17 4v16M21 10v4"/>`,
  playlist: `<path ${S} d="M4 6h11M4 11h11M4 16h6"/><circle ${S} cx="16" cy="17" r="2.5"/><path ${S} d="M18.5 17V8l3-1"/>`,
  help: `<circle ${S} cx="12" cy="12" r="9"/><path ${S} d="M9.5 9.5a2.6 2.6 0 0 1 5 .9c0 1.7-2.5 2.2-2.5 3.9M12 17.3v.01"/>`,
  // Chromecast (screen with radio waves in the lower left corner) and AirPlay (screen with a triangle at the bottom)
  cast: `<path ${S} d="M3.5 9V6a1.5 1.5 0 0 1 1.5-1.5h14A1.5 1.5 0 0 1 20.5 6v12a1.5 1.5 0 0 1-1.5 1.5h-5.5"/><path ${S} d="M3.5 12.5a7 7 0 0 1 7 7M3.5 16a3.5 3.5 0 0 1 3.5 3.5"/><circle fill="currentColor" cx="3.8" cy="19.2" r="1"/>`,
  airplay: `<path ${S} d="M7 17H5a1.5 1.5 0 0 1-1.5-1.5V5A1.5 1.5 0 0 1 5 3.5h14A1.5 1.5 0 0 1 20.5 5v10.5A1.5 1.5 0 0 1 19 17h-2"/><path fill="currentColor" d="M12 13.5l5 6.5H7z"/>`,
  output: `<rect ${S} x="5.5" y="2.5" width="13" height="19" rx="2.5"/><circle ${S} cx="12" cy="14.5" r="3.6"/><circle fill="currentColor" cx="12" cy="7.2" r="1.5"/>`,
  person: `<circle ${S} cx="12" cy="8" r="4"/><path ${S} d="M4 20c1.5-4 4.5-6 8-6s6.5 2 8 6"/>`,
  heart: `<path ${S} d="M12 20s-7-4.4-7-10a4 4 0 0 1 7-2.6A4 4 0 0 1 19 10c0 5.6-7 10-7 10z"/>`,
  // (ratings; filled by CSS where a star counts, see .stars)
  // (own note of an episode)
  note: `<path ${S} d="M6 3.5h9l3.5 3.5v13.5H6z M14.5 3.5V7.5h4 M9 12h6.5 M9 15.5h4.5"/>`,
  star: `<path ${S} d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8-4.3-4.1 5.9-.9z"/>`,
  scissors: `<circle ${S} cx="6" cy="6" r="2.5"/><circle ${S} cx="6" cy="18" r="2.5"/><path ${S} d="M8 7.5 20 17M8 16.5 20 7"/>`,
  folder: `<path ${S} d="M3.5 7a1.5 1.5 0 0 1 1.5-1.5h4.2l2 2.2H19a1.5 1.5 0 0 1 1.5 1.5v8.3a1.5 1.5 0 0 1-1.5 1.5H5a1.5 1.5 0 0 1-1.5-1.5z"/>`,
  comment: `<path ${S} d="M5 5h14a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-8l-4 3.5V16H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z"/>`,
  place: `<path ${S} d="M12 21s-6-5.6-6-11a6 6 0 0 1 12 0c0 5.4-6 11-6 11z"/><circle ${S} cx="12" cy="10" r="2.2"/>`,
  license: `<circle ${S} cx="12" cy="12" r="9"/><path ${S} d="M14.8 9.6a3.4 3.4 0 1 0 0 4.8"/>`,
  link: `<path ${S} d="M10 14a4.5 4.5 0 0 0 6.4 0l3-3a4.5 4.5 0 0 0-6.4-6.4l-1.2 1.2M14 10a4.5 4.5 0 0 0-6.4 0l-3 3a4.5 4.5 0 0 0 6.4 6.4l1.2-1.2"/>`,
  volume: `<path ${S} d="M4 9.5v5h4l5 4v-13l-5 4zM16.5 9a4 4 0 0 1 0 6"/>`,
  refresh: `<path ${S} d="M20 11a8 8 0 1 0-2 5.5M20 4v7h-7"/>`,
  plus: `<path ${S} d="M12 5v14M5 12h14"/>`,
  trash: `<path ${S} d="M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13"/>`,
  // Edit (a note): a pencil
  edit: `<path ${S} d="M4 20h4L19 9l-4-4L4 16z"/><path ${S} d="M13.5 6.5l4 4"/>`,
  chevron: `<path ${S} d="M15 5l-7 7 7 7"/>`,
  video2: `<rect x="2" y="5" width="20" height="14" rx="2" fill="currentColor"/>`,
  back15: `<path ${S} d="M12 5a8 8 0 1 1-7.5 5.2M12 2v6L8 5z"/><text x="12" y="16" font-size="7.5" font-weight="700" text-anchor="middle" fill="currentColor" stroke="none">15</text>`,
  fwd30: `<path ${S} d="M12 5a8 8 0 1 0 7.5 5.2M12 2v6l4-3z"/><text x="12" y="16" font-size="7.5" font-weight="700" text-anchor="middle" fill="currentColor" stroke="none">30</text>`,
  info: `<circle ${S} cx="12" cy="12" r="9"/><path ${S} d="M12 11v5M12 8v.01"/>`,
  chart: `<path ${S} d="M5 20V10M12 20V4M19 20v-7"/>`,
  // Warning sign of a show whose last update failed: triangle in the button color with a white edge (so that it stays visible on the cover
  // placeholder, which has the same color) and a white exclamation mark
  warn: '<path d="M12 2.6 22.8 21.4H1.2Z" fill="currentColor" stroke="#fff" stroke-width="2" stroke-linejoin="round"/><path d="M12 9v5.8" stroke="#fff" stroke-width="2.6" stroke-linecap="round"/><circle cx="12" cy="18.1" r="1.5" fill="#fff"/>',
  sliders: `<path ${S} d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle ${S} cx="15" cy="7" r="2"/><circle ${S} cx="9" cy="17" r="2"/>`,
  menu: `<path ${S} d="M4 6.5h16M4 12h16M4 17.5h16"/>`,
  // Subtitles (since 3.5.6): a screen with two lines of text
  cc: `<rect ${S} x="3" y="5" width="18" height="14" rx="2.5"/><path ${S} d="M7 12.5h5M14.5 12.5H17M7 15.5h3M12.5 15.5H17"/>`,
  // Read-along view (since 3.5.6): large and small lines of text
  readalong: `<path ${S} d="M4 6h10M4 11.5h16M4 17h12"/><path ${S} stroke-width="2.6" d="M4 11.5h16"/>`,
  gear: `<path ${S} d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle ${S} cx="12" cy="12" r="3"/>`,
};
// SVG text of an icon in the desired size
const icon = (n, sz = 20) => `<svg viewBox="0 0 24 24" width="${sz}" height="${sz}" aria-hidden="true" focusable="false">${ICONS[n]}</svg>`;
// Icon as a DOM element (for use inside h())
const ic = (n, sz) => h('span', { html: icon(n, sz), style: 'display:inline-flex' });
// Replaces the content of an element (selector or element) with an icon
const setIcon = (sel, n, sz = 20) => { const e = typeof sel === 'string' ? $(sel) : sel; e.innerHTML = icon(n, sz); };

// Address of a cover via the cover protocol podcasts-art (the core loads the image once, scales it down to 480 pixels and keeps it in its
// cover cache, see media.rs)
const art = api.art;
// Cover tile; the image is only loaded once it becomes visible (lazy loading). Without an image - or if it cannot be loaded - the
// placeholder of styles.css shows: a gradient of the button color with the app logo (see .cover / .np-art).
const coverImg = (url) => h('img', { src: art(url), loading: 'lazy', decoding: 'async', alt: '', draggable: 'false', onerror: (ev) => ev.target.remove() });
function cover(url, extra) {
  const c = h('div', { class: 'cover' + (extra ? ' ' + extra : '') });
  if (url) c.append(coverImg(url));
  return c;
}

/* ================= Language ================= */
// Multilingual UI: window.I18N (from i18n-a.js/i18n-b.js/i18n-c.js) holds one dictionary { key: text } per language
const I18N = window.I18N;
// Order of the languages in the selection; at the same time the list of supported languages
const LANG_ORDER = ['de', 'en', 'cs', 'cy', 'da', 'fr', 'ga', 'it', 'nl', 'no', 'pl', 'pt', 'sk', 'sv', 'es'];
// LANG = active language, LOC = matching locale code for Intl formatting (Norwegian: 'nb'),
// dateFmt/rtf/numFmt = formatters for dates, 'today/yesterday' and numbers in this language
// plural = Intl.PluralRules of the language (decides between the singular and plural form of a text, see t())
let LANG = 'en', LOC = 'en', dateFmt, rtf, numFmt, plural = new Intl.PluralRules('en');
// t(): returns the text for a key in the active language (falling back to English, finally the key itself).
// Placeholders of the form {name} are replaced by the values from v, e.g. t('ep.left', { t: '5 min' }).
// Texts that depend on a number have the form { one: '...', other: '...' } (further plural categories of the language are possible):
// the form is chosen by the language's plural rules from the number v.n, e.g. t('shows.count', { n: 1 }) -> '1 subscribed'.
// If the language has no text for the needed category, 'other' is used.
const t = (k, v) => {
  let s = (I18N[LANG] && I18N[LANG][k]) ?? I18N.en[k] ?? k;
  if (s && typeof s === 'object') s = s[plural.select(v && v.n)] ?? s.other;
  if (v) s = s.replace(/\{(\w+)\}/g, (_, n) => (v[n] ?? ''));
  return s;
};
// From the list of system languages (by priority) pick the first supported one; if there is none, English is used
function systemLang(list) {
  for (const l of list || []) {
    let b = String(l).toLowerCase().split(/[-_]/)[0];
    if (b === 'nb' || b === 'nn') b = 'no';
    if (LANG_ORDER.includes(b)) return b;
  }
  return 'en';
}
// Switches the language and creates the matching formatters
function setLang(code) {
  LANG = I18N[code] ? code : 'en';
  LOC = LANG === 'no' ? 'nb' : LANG;
  dateFmt = new Intl.DateTimeFormat(LOC, { day: 'numeric', month: 'short', year: 'numeric' });
  rtf = new Intl.RelativeTimeFormat(LOC, { numeric: 'auto' });
  numFmt = new Intl.NumberFormat(LOC);
  plural = new Intl.PluralRules(LOC);
  document.documentElement.lang = LOC;
}
// Translates the elements that are fixed in the HTML: data-t = text, data-ph = placeholder, data-title = tooltip, data-aria = name
function applyStatic() {
  document.querySelectorAll('[data-t]').forEach((e) => { e.textContent = t(e.dataset.t); });
  document.querySelectorAll('[data-ph]').forEach((e) => { e.placeholder = t(e.dataset.ph); });
  document.querySelectorAll('[data-title]').forEach((e) => { e.title = t(e.dataset.title); });
  // data-aria = name for screen readers (areas of the window, sliders, the search field)
  document.querySelectorAll('[data-aria]').forEach((e) => { e.setAttribute('aria-label', t(e.dataset.aria)); });
}
// Capitalise the first letter (locale-aware)
const cap = (s) => s.charAt(0).toLocaleUpperCase(LOC) + s.slice(1);
// Date for episode lists: 'Today', 'Yesterday', weekday (within a week), otherwise the date - each in the active language
function fmtDate(ms) {
  if (!ms) return '';
  const d = new Date(ms), now = new Date();
  const days = Math.floor((new Date(now.getFullYear(), now.getMonth(), now.getDate()) - new Date(d.getFullYear(), d.getMonth(), d.getDate())) / 864e5);
  if (days === 0) return cap(rtf.format(0, 'day'));
  if (days === 1) return cap(rtf.format(-1, 'day'));
  if (days > 1 && days < 7) return cap(d.toLocaleDateString(LOC, { weekday: 'long' }));
  return dateFmt.format(d);
}
// Duration in hours/minutes, e.g. '1 hr 5 min' (at least 1 minute)
function fmtMin(sec) {
  const m = Math.max(1, Math.round(sec / 60));
  return m >= 60 ? `${Math.floor(m / 60)} ${t('uh')} ${m % 60 ? (m % 60) + ' ' + t('um') : ''}`.trim() : `${m} ${t('um')}`;
}
// Time display of the player: m:ss or h:mm:ss
function fmtClock(sec) {
  sec = Math.max(0, Math.floor(sec || 0));
  const hh = Math.floor(sec / 3600), mm = Math.floor((sec % 3600) / 60), ss = sec % 60;
  return (hh ? hh + ':' + String(mm).padStart(2, '0') : mm) + ':' + String(ss).padStart(2, '0');
}
// File size in MB or GB
const fmtBytes = (b) => (b > 1e9 ? (b / 1e9).toFixed(1) + ' GB' : (b / 1e6).toFixed(b < 1e7 && b > 0 ? 1 : 0) + ' MB');

// Readable text of an error from the core (it answers with the text of the error; a leading 'Error: ' only matters to developers)
// (errShown: an error text was just made - the message that shows it is announced urgently to screen readers, see toast())
let errShown = false;
const errText = (e) => { errShown = true; queueMicrotask(() => { errShown = false; }); return String((e && e.message) || e).replace(/^(\w*Error):\s*/, ''); };
// Toast: short status message at the bottom edge, disappears after 2.6 s (setting 'Show messages longer': at least 7 s). Screen
// readers hear it through the live regions of a11y.js (the toast itself is hidden from them); errors (urgent, or with an error text from
// errText) interrupt, other messages are read when the reader is idle.
let toastT;
function toast(msg, ms = 2600, urgent = false) {
  const t = $('#toast'); t.textContent = msg; t.classList.add('show');
  if (SET.toastLong) ms = Math.max(ms * 2.5, 7000);
  clearTimeout(toastT); toastT = setTimeout(() => t.classList.remove('show'), ms);
  if (typeof announce === 'function') announce(msg, urgent || errShown);
}

// Security: descriptions come from foreign feeds and may contain arbitrary HTML. sanitize() builds a clean fragment from it
// that contains only a few harmless tags (without attributes, except http(s) links); scripts, frames etc. are discarded.
const ALLOWED = new Set(['P', 'BR', 'UL', 'OL', 'LI', 'A', 'B', 'STRONG', 'I', 'EM', 'H1', 'H2', 'H3', 'H4', 'BLOCKQUOTE']);
// Converts feed HTML (or plain text) into a safe DOM fragment. Plain text is split into paragraphs.
function sanitize(html) {
  html = html || '';
  if (!/<[a-z][\s\S]*>/i.test(html)) html = html.split(/\n{2,}/).map((p) => '<p>' + p.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/\n/g, '<br>') + '</p>').join('');
  const doc = new DOMParser().parseFromString(html, 'text/html');
  const out = document.createDocumentFragment();
  (function walk(src, dst) {
    for (const n of src.childNodes) {
      if (n.nodeType === 3) dst.append(n.textContent);
      else if (n.nodeType === 1) {
        if (['SCRIPT', 'STYLE', 'IFRAME', 'OBJECT'].includes(n.tagName)) continue;
        if (ALLOWED.has(n.tagName)) {
          const el = document.createElement(n.tagName.toLowerCase());
          if (n.tagName === 'A') { const href = n.getAttribute('href') || ''; if (/^https?:/i.test(href)) { el.setAttribute('href', href); el.dataset.ext = '1'; } }
          walk(n, el); dst.append(el);
        } else walk(n, dst);
      }
    }
  })(doc.body, out);
  return out;
}
// External links in descriptions open in the default browser instead of in the program window
document.addEventListener('click', (e) => {
  const a = e.target.closest && e.target.closest('a[data-ext]');
  if (a) { e.preventDefault(); api.openExternal(a.getAttribute('href')); }
});

// Virtual list: creates only the rows/tiles that are currently visible (plus a buffer). This keeps the UI smooth even with tens of thousands of episodes.
/* ================= Virtual list / grid ================= */
// VList(scroller, source, render, rowH, grid): displays the entries of 'source' (object with count and get(i)).
//   render(item, index) creates the element of an entry; rowH = row height; with 'grid' ({minW, text, gap}) a tile grid with an automatic number of columns is formed.
class VList {
  constructor({ scroller, source, render, rowH, grid }) {
    Object.assign(this, { scroller, source, render, rowH, grid });
    this.host = h('div', { class: 'vhost' });
    this.rows = new Map();
    this.cols = 1; this.cellW = 0;
    this.onScroll = () => this.schedule();
    scroller.addEventListener('scroll', this.onScroll, { passive: true });
    // (the width of the list itself is watched too: it changes without the scroll area, e.g. when the page around it changes)
    this.lastW = -1;
    this.ro = new ResizeObserver(() => { const w = this.host.clientWidth; if (w !== this.lastW || !this.grid) { this.lastW = w; this.layout(); } });
    this.ro.observe(scroller); this.ro.observe(this.host);
    source.onload = () => this.update(true);
  }
  // Recomputes columns/row height (e.g. after a window resize) and sets the total height so that the scroll bar is correct
  layout() {
    const w = this.host.clientWidth || this.scroller.clientWidth - 64;
    if (this.grid) {
      const { minW, text, gap } = this.grid;
      this.cols = Math.max(1, Math.floor((w + gap) / (minW + gap)));
      this.cellW = (w - gap * (this.cols - 1)) / this.cols;
      this.rowH = this.cellW + text + gap;
    }
    const rows = Math.ceil(this.source.count / this.cols);
    this.host.style.height = rows * this.rowH + 'px';
    for (const r of this.rows.values()) r.el.remove();
    this.rows.clear();
    this.update();
  }
  // Update at most once per screen refresh (requestAnimationFrame)
  schedule() { if (this.raf) return; this.raf = requestAnimationFrame(() => { this.raf = 0; this.update(); }); }
  // Removes rows that are no longer visible and creates the newly visible ones. fillOnly: only replace placeholders whose data has been loaded in the meantime.
  // Indexes of the first and last entry on screen (with 3 rows reserve above and below) for 'count' entries
  range(count = this.source.count) {
    const top = this.host.getBoundingClientRect().top - this.scroller.getBoundingClientRect().top;
    const viewH = this.scroller.clientHeight;
    const rowsTotal = Math.ceil(count / this.cols);
    const r0 = Math.max(0, Math.floor(-top / this.rowH) - 3);
    const r1 = Math.min(rowsTotal - 1, Math.ceil((viewH - top) / this.rowH) + 3);
    return [r0 * this.cols, Math.min(count - 1, (r1 + 1) * this.cols - 1)];
  }
  update(fillOnly) {
    if (!this.host.isConnected) return;
    const [a, b] = this.range();
    for (const [i, r] of this.rows) {
      if (i < a || i > b) { r.el.remove(); this.rows.delete(i); }
      else if (fillOnly && !r.loaded && this.source.get(i)) { r.el.remove(); this.rows.delete(i); }
    }
    if (this.source.ensure) this.source.ensure(a, b);
    for (let i = a; i <= b; i++) {
      if (this.rows.has(i)) continue;
      const item = this.source.get(i);
      const el = this.render(item, i);
      const row = Math.floor(i / this.cols), col = i % this.cols;
      el.style.top = row * this.rowH + 'px';
      if (this.grid) { el.style.left = col * (this.cellW + this.grid.gap) + 'px'; el.style.width = this.cellW + 'px'; el.style.height = this.rowH - this.grid.gap + 'px'; }
      else { el.style.left = '0'; el.style.right = '0'; el.style.height = this.rowH + 'px'; }
      // (in the order of the entries, so that the order in the document - keyboard, screen readers - is the visible one)
      let ref = null, best = Infinity;
      for (const [j, r] of this.rows) if (j > i && j < best) { best = j; ref = r.el; }
      this.host.insertBefore(el, ref);
      this.rows.set(i, { el, loaded: !!item });
    }
  }
  // Reloads the data after a change (episode lists): the number and the pages on screen are loaded first, then only the rows whose data
  // changed are drawn again - the list stays where it is, nothing flickers. Returns the new number (null if a newer reload came in between).
  async reload() {
    const src = this.source;
    if (!src.scope) return src.count;
    const ver = ++src.ver; src.pending.clear();
    const count = await api.eps.count(src.scope);
    if (ver !== src.ver || !this.host.isConnected) return null;
    const [a, b] = this.range(count);
    const pages = new Map();
    if (count && b >= a) {
      const ps = []; for (let p = (a / PAGE) | 0; p <= ((b / PAGE) | 0); p++) ps.push(p);
      const res = await Promise.all(ps.map((p) => api.eps.range(src.scope, p * PAGE, PAGE)));
      if (ver !== src.ver) return null;
      ps.forEach((p, i) => pages.set(p, res[i]));
    }
    const before = new Map([...this.rows.keys()].map((i) => [i, src.get(i)]));
    src.count = count; src.pages = pages;
    this.host.style.height = Math.ceil(count / this.cols) * this.rowH + 'px';
    for (const [i, r] of this.rows) {
      const it = src.get(i), old = before.get(i);
      if (!it || !old || JSON.stringify(it) !== JSON.stringify(old)) { r.el.remove(); this.rows.delete(i); }
    }
    this.update();
    return count;
  }
  // Redraws the visible entries for which fn(item) is true (e.g. after the playback state changed)
  redrawWhere(fn) {
    for (const [i, r] of this.rows) {
      const item = this.source.get(i);
      if (!item || !fn(item)) continue;
      const el = this.render(item, i);
      el.style.cssText = r.el.style.cssText;
      r.el.replaceWith(el); r.el = el;
    }
  }
  // Inserts the list into the page
  mount(parent) { parent.append(this.host); this.layout(); }
  // Ends the list (removes event listeners)
  destroy() { this.scroller.removeEventListener('scroll', this.onScroll); this.ro.disconnect(); }
}

// Data source for episode lists: loads the data page by page (80 entries) from the core, and only the pages currently needed
const PAGE = 80;
// PagedSource(scope): scope describes the view (see db.rs). count = total, pages = loaded pages, pending = running requests,
// ver = version counter so that late replies of outdated requests are ignored
class PagedSource {
  constructor(scope) { this.scope = scope; this.count = 0; this.pages = new Map(); this.pending = new Set(); this.ver = 0; }
  // Load the number of entries
  async init() { this.count = await api.eps.count(this.scope); return this; }
  // Entry no. i if its page is already loaded (otherwise undefined -> a placeholder is shown)
  get(i) { const p = this.pages.get((i / PAGE) | 0); return p ? p[i % PAGE] : undefined; }
  // Makes sure all pages for the entries a..b are loaded; afterwards notifies the list via onload
  ensure(a, b) {
    for (let p = (a / PAGE) | 0; p <= ((b / PAGE) | 0); p++) {
      if (this.pages.has(p) || this.pending.has(p)) continue;
      this.pending.add(p);
      const ver = this.ver;
      api.eps.range(this.scope, p * PAGE, PAGE).then((rows) => {
        if (ver !== this.ver) return;
        this.pending.delete(p); this.pages.set(p, rows);
        this.onload && this.onload();
      });
    }
  }
  // Changes fields of an already loaded episode in memory (e.g. played, dl_state) without reloading
  patch(id, f) { for (const rows of this.pages.values()) for (const r of rows) if (r.id === id) Object.assign(r, f); }
}
// Data source for small, completely loaded lists (e.g. the shows)
class ArraySource {
  constructor(arr) { this.arr = arr; this.count = arr.length; }
  get(i) { return this.arr[i]; }
}

// Global state of the UI
/* ================= State ================= */
// shows = subscribed shows (+ showById, subscribedUrls for fast lookup), route/history = current view and history,
// ep = currently loaded episode, queueIds = episodes in the queue, dl = running downloads, lists = active virtual lists of the view,
// speed = playback speed, sleep = sleep timer, filter = filter of the show overview (added below), review = review of the year
const state = {
  shows: [], showById: new Map(), subscribedUrls: new Set(),
  route: null, history: [],
  ep: null, queueIds: new Set(),
  // reminders 'Listen later': episode id -> time in ms (since 3.5.5, see loadReminders)
  reminders: new Map(),
  dl: new Map(), // id -> {state, received, total}
  lists: [],
  refreshers: [], // episode lists that update themselves after data changes (see episodeList)
  viewRefresh: null, // update of the rest of the view after data changes (set by the view; see applyChanges)
  speed: 1, sleep: null,
  review: null, // data of the review of the year while it can be seen (see loadReview)
};
// main = main area (views), media = the <video> element that plays audio AND video
const main = $('#main');
const media = $('#media');

// Reloads the subscribed shows (after subscription changes/updates)
async function loadShows() {
  state.shows = await api.shows.list();
  state.showById = new Map(state.shows.map((s) => [s.id, s]));
  state.subscribedUrls = new Set(state.shows.map((s) => s.feed_url));
  // (local podcasts: folders on this computer, see local.rs - their files are never downloaded, deleted or shared)
  state.localShows = new Set(state.shows.filter((s) => isLocalUrl(s.feed_url)).map((s) => s.id));
}
const isLocalUrl = (u) => typeof u === 'string' && u.startsWith('local:');
const isLocalEp = (e) => !!(e && state.localShows && state.localShows.has(e.show_id)) || isLocalUrl(e && e.audio_url);
// Reloads the ids of the episodes in the queue
const queueRefresh = async () => { state.queueIds = new Set(await api.queue.ids()); };

// Applies a change to an episode (e.g. 'played') to all visible lists and the current playback
function patchEpisode(id, f) {
  for (const l of state.lists) { l.source.patch && l.source.patch(id, f); l.redrawWhere((it) => it.id === id); }
  if (state.ep && state.ep.id === id) Object.assign(state.ep, f);
}

// Navigation in the sidebar and switching pages
/* ================= Navigation ================= */
// Entries of the sidebar: id = name of the view (VIEWS), label = translation key, icon; { h } = sub heading
const NAV = [
  { id: 'nowplaying', label: 'nav.nowplaying', icon: 'nowplaying' },
  { id: 'home', label: 'nav.home', icon: 'play' },
  { id: 'discover', label: 'nav.discover', icon: 'compass' },
  // (only from 15 December to 15 January, with statistics on, while there is listening in that year and the user did not hide it)
  { id: 'review', label: 'nav.review', icon: 'review' },
  { h: 'nav.library' },
  { id: 'shows', label: 'nav.shows', icon: 'shows' },
  { id: 'latest', label: 'nav.latest', icon: 'clock' },
  { id: 'playlists', label: 'nav.playlists', icon: 'playlist' },
  { id: 'saved', label: 'nav.saved', icon: 'bookmark' },
  { id: 'favorites', label: 'nav.favorites', icon: 'star' },
  { id: 'bookmarks', label: 'nav.bookmarks', icon: 'flag' },
  { id: 'downloads', label: 'nav.downloads', icon: 'download' },
  { id: 'history', label: 'nav.history', icon: 'history' },
  { id: 'transcripts', label: 'nav.transcripts', icon: 'transcript' },
];
// Rebuilds the sidebar in the current language
// Views that can be switched off in the settings: 'Recommendations' (homeOn), 'Discover' (discoverOn) and 'History' (historyOn); the
// review of the year exists only in its season (see reviewYear / loadReview)
const viewOn = (id) => (id === 'discover' ? SET.discoverOn !== false : id === 'home' ? SET.homeOn !== false : id === 'history' ? SET.historyOn !== false
  : id === 'review' ? !!state.review : true);
// Views that are always in the same place (keyboard shortcuts, menu, start view): all but the seasonal review of the year
const fixedViews = () => NAV.filter((n) => n.id && n.id !== 'review' && viewOn(n.id));
// The view to show instead of a switched off one, and at program start: 'Recommendations', otherwise the shows; without subscriptions
// 'Discover' (if it is on)
const startView = () => (!state.shows.length && viewOn('discover') ? 'discover' : viewOn('home') ? 'home' : 'shows');
// The view at program start: the one chosen in the settings (default 'Shows'; if it is switched off, 'Shows'); without subscriptions
// 'Discover' (if it is on), so that a new user can find podcasts at once
const firstView = () => (!state.shows.length && viewOn('discover') ? 'discover' : NAV.some((n) => n.id === SET.startView) && viewOn(SET.startView) ? SET.startView : 'shows');
function buildNav() {
  const nav = $('#nav'); nav.replaceChildren();
  for (const n of NAV) {
    if (n.h) { nav.append(h('div', { class: 'nav-h' }, t(n.h))); continue; }
    if (!viewOn(n.id)) continue; // switched off in the settings
    nav.append(h('button', { class: 'nav-i', 'data-nav': n.id, onclick: () => go({ name: n.id }) }, ic(n.icon, 18), t(n.label), h('span', { class: 'badge', id: 'bd-' + n.id })));
  }
}
// Highlights the entry of the current view
function highlightNav() {
  const name = state.route && state.route.name;
  document.querySelectorAll('.nav-i').forEach((b) => { b.classList.toggle('on', b.dataset.nav === name); if (b.dataset.nav === name) b.setAttribute('aria-current', 'page'); else b.removeAttribute('aria-current'); });
}

// Tears down the current view (ends virtual lists)
function disposeView() {
  state.lists.forEach((l) => l.destroy());
  state.lists = [];
  state.refreshers = []; state.viewRefresh = null;
}
// Switches to the view 'route' ({ name, q, ... }): dispose the old view, clear the main area, build the new view.
// route.q = search text of the view (see the section 'Search'); a route without q shows the view without a search, so navigating to
// another view clears the search field. replace=true: do not store in the history (back button). Errors are shown in the view.
// A video shown in the large stage would cover the view, so navigating switches it to the small window (keepStage: rebuilding the
// same view, e.g. after a language change or new data, leaves it alone).
async function go(route, { replace = false, keepStage = false } = {}) {
  // A view that is switched off in the settings: go to the start view instead ('Up next' became part of 'Now playing' in 2.0)
  if (route.name === 'queue') route = { name: 'nowplaying' };
  if (!viewOn(route.name)) route = { name: viewOn('home') ? 'home' : 'shows' };
  if (!keepStage && state.stageMode === 'big') setStageMode('mini');
  if (!replace && state.route) {
    state.history.push(state.route);
    // Phones: one entry in the WebView history per view, so that the system back button (which goes back in the WebView history)
    // leads back here instead of closing the program (see the 'popstate' handler under 'Phones')
    if (MOBILE) history.pushState({ v: state.history.length }, '');
  }
  state.route = route;
  disposeView();
  highlightNav();
  syncSearchField();
  main.replaceChildren();
  main.scrollTop = 0;
  try { await (VIEWS[route.name] || VIEWS.home)(route); }
  catch (e) { main.replaceChildren(h('div', { class: 'empty' }, h('h3', null, t('err.title')), errText(e))); }
  paintTopbar();
  // Screen readers: the name of the new view (not when the same view is only rebuilt)
  if (!keepStage && typeof announce === 'function') { const h1 = main.querySelector('h1'); const nav = $(`.nav-i[data-nav="${route.name}"]`); const name = (h1 && h1.textContent) || (nav && nav.textContent); if (name) announce(name); }
}
// Back to the previous view (or to the start page)
function back() { const r = state.history.pop(); if (r) go(r, { replace: true }); else go({ name: startView() }, { replace: true }); }
// Rebuild the current view (e.g. after a language change)
const rerender = () => go(state.route, { replace: true, keepStage: true });

// Presentation of an episode in lists
/* ================= Episode row ================= */
// Label/icon of the play button: played, pause, 'x min left' or total duration
function playLabel(e) {
  if (e.played) return ['check', t('ep.played')];
  if (state.ep && state.ep.id === e.id && !media.paused) return ['pause', t('ep.pause')];
  if (e.position > 5 && e.duration) return ['play', t('ep.left', { t: fmtMin(Math.max(0, e.duration - e.position)) })];
  return ['play', e.duration ? fmtMin(e.duration) : t('ep.play')];
}
// Download button of an episode: download / progress ring (click = cancel) / downloaded (click = delete)
function dlButton(e) {
  const d = state.dl.get(e.id) || (e.dl_state ? { state: e.dl_state } : null);
  const st = d && d.state;
  const b = h('button', { 'data-dl': e.id });
  if (st === 'done') { b.title = t('ep.dlDone'); b.classList.add('dl-done'); b.innerHTML = icon('dldone', 18); b.onclick = (ev) => { ev.stopPropagation(); api.dl.remove(e.id); }; }
  else if (st === 'downloading' || st === 'queued') {
    const pct = d.total ? Math.round((d.received / d.total) * 100) : 0;
    b.title = t('ep.dlBusy');
    b.append(h('span', { class: 'ring' + (d.total ? '' : ' ind'), style: `--p:${pct}` }));
    b.onclick = (ev) => { ev.stopPropagation(); api.dl.cancel(e.id); };
  } else { b.title = t('ep.dl'); b.innerHTML = icon('download', 18); b.onclick = (ev) => { ev.stopPropagation(); api.dl.start(e.id); }; }
  return b;
}
// Snippets of the episode descriptions (episode rows): they are cut off only between words, and a shortened text ends with ' […]'.
// The rows show two lines (CSS). How many words fit is computed without the layout of the page: the words are measured with a canvas
// in the font of the snippets (widths kept in a cache) and wrapped like the browser does - so even fast scrolling through long lists
// costs no extra layout work. The rows that are created in one frame are fitted together after one reading of the width.
// The stored snippets are up to 800 characters long (since 2.1.0), so that wide windows fill both lines; the narrower the row, the
// fewer words are shown. Older snippets that the feed reader cut inside a word at 240 characters (before 2.0.2) lose the broken word.
const FIT_LINES = 2, FIT_TAIL = '[…]';
const fitCtx = document.createElement('canvas').getContext('2d');
const fitWidths = new Map(), fitQueue = new Set();
let fitFont = '', fitRaf = 0;
function fitSnippet(el, text) {
  let tx = String(text || '');
  if (tx.length >= 230 && tx.length <= 240 && !/\[…\]$/.test(tx)) tx = tx.replace(/\s+\S*$/, '').replace(/[\s,;:–—-]+$/, '') + ' ' + FIT_TAIL;
  el._full = tx; el.textContent = tx;
  if (tx) { fitQueue.add(el); if (!fitRaf) fitRaf = requestAnimationFrame(runFit); }
  return el;
}
const wordW = (w) => {
  let v = fitWidths.get(w);
  if (v === undefined) { v = fitCtx.measureText(w).width; if (fitWidths.size > 30000) fitWidths.clear(); fitWidths.set(w, v); }
  return v;
};
// Text that fits into 'lines' lines of the width W: the whole text or the first words and ' […]'
function fitText(full, W) {
  const words = full.replace(/\s*\[…\]$/, '').split(/\s+/).filter(Boolean);
  const truncated = words.length && /\[…\]$/.test(full);
  const sp = wordW(' ');
  // greedy wrap: line and end position of every word
  const line = [], end = [];
  let ln = 0, x = 0;
  for (let i = 0; i < words.length; i++) {
    const w = wordW(words[i]);
    if (x > 0 && x + sp + w > W) { ln++; x = 0; }
    x = x > 0 ? x + sp + w : w;
    line.push(ln); end.push(x);
  }
  const tailFits = (k) => { // the first k words and the tail fit?
    if (!k) return false;
    const l = line[k - 1], e = end[k - 1], tw = wordW(FIT_TAIL);
    return e + sp + tw <= W ? l < FIT_LINES : l + 1 < FIT_LINES && tw <= W;
  };
  if (!words.length || line[words.length - 1] < FIT_LINES) {
    if (!truncated || tailFits(words.length)) return full;
  }
  let k = words.length;
  while (k > 0 && (line[k - 1] >= FIT_LINES || !tailFits(k))) k--;
  return k ? words.slice(0, k).join(' ').replace(/[\s,;:–—-]+$/, '') + ' ' + FIT_TAIL : '';
}
function runFit() {
  fitRaf = 0;
  const els = [...fitQueue].filter((el) => el.isConnected); fitQueue.clear();
  if (!els.length) return;
  // read (one layout for all), then compute, then write
  const font = getComputedStyle(els[0]).font;
  if (font !== fitFont) { fitFont = font; fitCtx.font = font; fitWidths.clear(); }
  const ws = els.map((el) => el.clientWidth);
  els.forEach((el, i) => { if (ws[i] > 0) { const tx = fitText(el._full, ws[i] - 2); if (el.textContent !== tx) el.textContent = tx; } });
}
// the width of the rows changes with the window: fit the visible snippets again
let fitResize = 0;
window.addEventListener('resize', () => { clearTimeout(fitResize); fitResize = setTimeout(() => document.querySelectorAll('.ep .sn').forEach((el) => { if (el._full) { fitQueue.add(el); if (!fitRaf) fitRaf = requestAnimationFrame(runFit); } }), 150); });
// When an episode was heard ('History'): 'Heard: today, 14:05' / 'yesterday, …' / date and time
function fmtHeard(ms) {
  const d = new Date(ms), now = new Date(), day = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(now) - day(d)) / 864e5), f = fmtDayTime(ms);
  return t('hist.heard', { d: diff === 0 ? t('hist.today', { t: f.t }) : diff === 1 ? t('hist.yesterday', { t: f.t }) : f.d + ', ' + f.t });
}
// Creates an episode row (cover, date, title, snippet, play button, progress, actions). If e is empty, a placeholder is
// shown until the data arrives. The currently playing episode is highlighted. opts.heard: the meta line names when it was heard
// instead of the publication date ('History').
function episodeRow(e, i, opts = {}) {
  if (!e) return h('div', { class: 'ep' }, h('div', { class: 'cover', style: 'width:92px' }), h('div', { class: 'body' }, h('div', { class: 'skel', style: 'width:30%' }), h('div', { class: 'skel', style: 'width:70%' }), h('div', { class: 'skel' })));
  const now = state.ep && state.ep.id === e.id;
  const play = opts.play || ((x) => playEpisode(x.id));
  const [pi, pl] = playLabel(e);
  const prog = e.position > 5 && e.duration && !e.played ? h('div', { class: 'prog' }, h('i', { style: `width:${Math.min(100, (e.position / e.duration) * 100)}%` })) : null;
  const dls = (state.dl.get(e.id) || {}).state || e.dl_state; // running downloads are labelled in the meta line
  // season and number of the episode ('Season 2 · Episode 5'; the name of the season if the feed gives one)
  const seNo = [e.season != null && e.season >= 0 ? (e.season_name || t('ep.season', { s: e.season })) : null, e.episode_no != null && e.episode_no >= 0 ? t('ep.no', { n: e.episode_no }) : null].filter(Boolean).join(' · ');
  const meta = [opts.heard && e.last_played ? fmtHeard(e.last_played) : fmtDate(e.pub_date), opts.showName ? e.show_title : null, seNo || null, dls === 'queued' ? t('dl.queued') : dls === 'downloading' ? t('dl.running') : null].filter(Boolean).join(' · ');
  const kind = e.ep_type === 'trailer' || e.ep_type === 'bonus' ? h('span', { class: 'ep-kind' }, t('ep.' + e.ep_type)) : null;
  // (own rating: small stars after the meta line; screen readers get it as text in the summary of the row)
  const noteMark = e.has_note ? h('span', { class: 'ep-note', title: t('note.has'), 'aria-hidden': 'true', html: icon('note', 13) }) : null;
  // (a reminder 'Listen later', since 3.5.5: a small clock with the time as its tooltip)
  const remAt = state.reminders.get(e.id);
  const remMark = remAt ? h('span', { class: 'ep-note', title: t('rem.at', { d: fmtDateTime(remAt) }), 'aria-hidden': 'true', html: icon('clock', 13) }) : null;
  const stars = e.rating > 0 ? h('span', { class: 'ep-stars', title: t('rate.n', { n: e.rating }), 'aria-hidden': 'true' }, '★'.repeat(e.rating)) : null;
  // (screen readers: the row is a group whose name sums it up - title, podcast, date, length and state; read when the focus enters it)
  const sum = [e.title, e.show_title, meta, e.duration ? fmtMin(e.duration) : null, now ? t('a11y.nowPlaying') : null, e.rating > 0 ? t('rate.label') + ': ' + t('rate.n', { n: e.rating }) : null, e.has_note ? t('note.has') : null, e.played ? t('ep.played') : prog ? pl : null, e.dl_state === 'done' ? t('ep.dlDone') : null].filter(Boolean).join(', ');
  const row = h('div', { class: 'ep' + (now ? ' now' : '') + (e.played ? ' played' : ''), 'data-ep': e.id, role: 'group', 'aria-label': sum, oncontextmenu: (ev) => { ev.preventDefault(); epMenu(e, ev.clientX, ev.clientY); } },
    h('div', { style: 'position:relative;flex:none;cursor:pointer', 'aria-label': t('a11y.playEp', { t: e.title }), onclick: () => play(e) },
      cover(e.image_url || e.show_image), h('div', { class: 'pl', html: icon(now && !media.paused ? 'pause' : 'play', 30) })),
    h('div', { class: 'body' },
      h('div', { class: 'm' }, e.is_video ? '▣ ' : '', meta, kind, stars, noteMark, remMark),
      h('div', { class: 'tt', onclick: () => openEpisode(e.id) }, e.title),
      e.tr_hit ? trHit(e) : fitSnippet(h('div', { class: 'sn' }), e.snippet || ''),
      h('div', { class: 'ft' },
        h('button', { class: 'pill', 'aria-label': t('a11y.playEp', { t: e.title }) + ' – ' + pl, onclick: () => play(e) }, ic(pi, 14), pl), prog)),
    h('div', { class: 'act' },
      e.dl_keep && e.dl_state ? h('span', { class: 'keep', title: t('dl.keepBadge'), html: icon('pin', 16) }) : null,
      dlButton(e),
      h('button', { title: t('ep.more'), onclick: (ev) => { const r = ev.currentTarget.getBoundingClientRect(); epMenu(e, r.right - 200, r.bottom + 4, opts.menu && opts.menu(e), opts.play); }, html: icon('more', 18) })));
  if (opts.menu || opts.play) row.oncontextmenu = (ev) => { ev.preventDefault(); epMenu(e, ev.clientX, ev.clientY, opts.menu && opts.menu(e), opts.play); };
  if (opts.reorder) dndRow(row, e, i, opts.reorder);
  return row;
}
// Hit of the transcript search in an episode row (column tr_hit, see trindex.rs: '<start>\x1f<snippet>' with the found words between
// \x02 and \x03): the time and the place in the text with the words marked - built from text nodes, never as HTML. A click plays from
// there (transcripts without times: opens the transcript).
function trHit(e) {
  const [start, snip] = String(e.tr_hit).split('\x1f');
  const at = start === '' ? null : Number(start);
  const parts = [];
  for (const [k, piece] of (snip || '').split('\x02').entries()) {
    if (k === 0) { parts.push(piece); continue; }
    const [hit, rest] = piece.split('\x03');
    parts.push(h('mark', null, hit), rest || '');
  }
  return h('div', { class: 'trhit', title: t('trs.playAt'), onclick: () => (at !== null && Number.isFinite(at) ? playAt(e.id, at) : openPanel('transcript', e.id)) },
    at !== null && Number.isFinite(at) ? h('span', { class: 'trhit-t' }, ic('play', 11), fmtStamp(at)) : ic('transcript', 13), h('span', { class: 'trhit-x' }, ...parts));
}
// Drag and drop of episode rows ('Up next', playlists): a row is dragged onto another one; a line above or below it shows where it lands.
// reorder.move(episode id, new index) does the move (the core writes the new order and reports the change, the list is reloaded);
// reorder.key tells the lists apart (a row can only be dropped into its own list). Near the top or bottom edge of the main area the view
// scrolls along. The rows of the virtual list can be replaced while dragging - so the state lives here, not in the row.
let dragState = null;
const clearDrop = () => document.querySelectorAll('.ep.drop-before, .ep.drop-after').forEach((r) => r.classList.remove('drop-before', 'drop-after'));
function dndRow(row, e, i, reorder) {
  row.draggable = true; row.classList.add('dnd');
  row.addEventListener('dragstart', (ev) => {
    dragState = { id: e.id, from: i, key: reorder.key, move: reorder.move, target: i };
    ev.dataTransfer.effectAllowed = 'move'; ev.dataTransfer.setData('text/plain', String(e.id));
    setTimeout(() => row.classList.add('dragging'), 0);
  });
  row.addEventListener('dragend', () => { row.classList.remove('dragging'); clearDrop(); dragState = null; });
  row.addEventListener('dragover', (ev) => {
    if (!dragState || dragState.key !== reorder.key) return;
    ev.preventDefault(); ev.dataTransfer.dropEffect = 'move';
    const r = row.getBoundingClientRect(), after = ev.clientY > r.top + r.height / 2;
    clearDrop(); row.classList.add(after ? 'drop-after' : 'drop-before');
    dragState.target = i + (after ? 1 : 0);
    // scroll along near the edges of the main area
    const m = main.getBoundingClientRect();
    if (ev.clientY < m.top + 90) main.scrollTop -= 18; else if (ev.clientY > m.bottom - 70) main.scrollTop += 18;
  });
  row.addEventListener('drop', (ev) => {
    if (!dragState || dragState.key !== reorder.key) return;
    ev.preventDefault();
    let to = dragState.target; if (to > dragState.from) to--;
    if (to !== dragState.from) dragState.move(dragState.id, to);
    clearDrop(); dragState = null;
  });
}
document.addEventListener('dragend', () => { clearDrop(); dragState = null; });
// List of all episodes of a view (scope) as a virtual list; shows 'empty' if there are none
// menu(e) = optional extra entries at the top of the episode menu (e.g. move up/down in a playlist)
// reorder = { key, move(episode id, index) }: rows can be moved by drag and drop (see dndRow)
// play(episode) = own action of the play buttons (e.g. a playlist: play from this episode on, see playFromPlaylist).
// heard = the rows name when the episode was heard ('History').
// After a data change the list is updated in place (wrap._refresh, see refreshLists); it may change between empty and not empty.
function episodeList(scope, { showName = true, empty, menu, reorder, play, heard } = {}) {
  const wrap = h('div');
  let vl = null;
  const emptyEl = () => empty || h('div', { class: 'empty' }, t('e.empty'));
  const mount = (src) => {
    vl = new VList({ scroller: main, source: src, rowH: 124, render: (e, i) => episodeRow(e, i, { showName, menu, reorder, play, heard }) });
    state.lists.push(vl); wrap.replaceChildren(); vl.mount(wrap);
  };
  const src = new PagedSource(scope);
  src.init().then(() => { if (src.count) mount(src); else wrap.replaceChildren(emptyEl()); });
  wrap._refresh = async () => {
    if (vl) {
      const n = await vl.reload();
      if (n === 0) { vl.destroy(); state.lists = state.lists.filter((x) => x !== vl); vl = null; wrap.replaceChildren(emptyEl()); }
    } else {
      const s2 = await new PagedSource(scope).init();
      if (s2.count && !vl && wrap.isConnected) mount(s2);
    }
  };
  state.refreshers.push(wrap);
  return wrap;
}
// Updates all episode lists on screen after a data change (see episodeList)
async function refreshLists() {
  state.refreshers = state.refreshers.filter((w) => w.isConnected);
  await Promise.all(state.refreshers.map((w) => w._refresh().catch(() => {})));
}

/* ================= Playlists ================= */
// Number of episodes and length of a playlist ('12 episodes · 5 hrs 10 min'); a smart playlist is named as such
const playlistInfo = (p) => [p.rules ? t('smart.badge') : '', t('info.epsCount', { n: p.n }), p.secs ? fmtDur(p.secs) : ''].filter(Boolean).join(' · ');
// Picture of a playlist: with episodes of one podcast its cover; with several podcasts their covers side by side like the apps in a
// folder on Android (2×2 up to 4 podcasts, 3×3 up to 9, 4×4 up to 16; with more than 16 the first 15 and a field with three dots);
// an empty playlist shows the placeholder with its icon
function playlistCover(p) {
  const covers = p.covers || [], n = covers.length + (p.more ? 1 : 0);
  if (n <= 1) {
    const c = h('div', { class: 'cover pl-cover' });
    if (covers[0]) c.append(coverImg(covers[0])); else c.append(h('span', { class: 'pl-ph', html: icon('playlist', 40) }));
    return c;
  }
  const g = n <= 4 ? 2 : n <= 9 ? 3 : 4;
  // (the grid lies inside the picture with a margin relative to the picture, so it looks the same in every size)
  const grid = h('div', { class: 'pl-in g' + g });
  for (const u of covers) grid.append(h('div', { class: 'pl-c' }, u ? coverImg(u) : null));
  if (p.more) grid.append(h('div', { class: 'pl-c more', html: icon('more', 20) }));
  return h('div', { class: 'cover pl-cover pl-grid' }, grid);
}
// Plays a playlist: the first episode starts, the others come first in 'Up next' (what was there plays afterwards, see playlists:play)
async function playPlaylist(p) {
  const first = await api.playlists.play(p.id);
  if (!first) { toast(t('pl.empty')); return; }
  await queueRefresh();
  playEpisode(first);
}
// Plays an episode in the view of a playlist: the episodes after it in the playlist come first in 'Up next'. The episode that is
// loaded already just pauses/continues.
async function playFromPlaylist(pid, id) {
  if (state.ep && state.ep.id === id) { playEpisode(id); return; }
  const first = await api.playlists.play(pid, id);
  if (!first) { playEpisode(id); return; }
  await queueRefresh();
  playEpisode(first);
}
async function renamePlaylist(p) {
  const name = await askName(t('pl.renameTitle'), p.name, t('pl.save'));
  if (name && name !== p.name) await api.playlists.rename(p.id, name);
}
async function deletePlaylist(p, leave) {
  if (!(await askConfirm(t('pl.deleteTitle'), t('pl.deleteText', { n: p.name }), t('pl.delete')))) return;
  await api.playlists.delete(p.id); toast(t('pl.deleted'));
  if (leave) go({ name: 'playlists' }, { replace: true });
}
/* ---- Sharing playlists (since 3.5.0, see playlistshare.rs) ---- */
// The window 'Share playlist': saved as a podcast list (the standard of Podcasting 2.0 - other podcast apps and this one open it and get
// the episodes from the feeds) or as an M3U8 playlist (the addresses of the files, for media players). Smart playlists are saved with the
// episodes they find now.
function sharePlaylist(p) {
  closeOverlay();
  let back;
  const save = async (fmt) => {
    back.remove();
    const n = await api.playlists.export(p.id, fmt).catch(() => -1);
    if (n === 0) toast(t('pl.empty'));
    else if (n > 0) toast(t('plShare.saved', { n }));
    else if (n === -1) toast(t('plShare.error'));
  };
  back = h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target === back) back.remove(); } },
    h('div', { class: 'sheet confirm pl-share', role: 'dialog', 'aria-label': t('plShare.title') }, h('h2', null, t('plShare.title')),
      h('div', { class: 'ro' }, t('plShare.text', { n: p.name })),
      p.rules ? h('p', { class: 'set-hint flat', style: 'margin-left:0' }, t('plShare.smart')) : null,
      h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: () => back.remove() }, t('info.cancel')),
        h('button', { class: 'btn sec', title: t('plShare.m3uHint'), onclick: () => save('m3u') }, t('plShare.m3u')),
        h('button', { class: 'btn', title: t('plShare.listHint'), onclick: () => save('podlist') }, ic('share', 16), t('plShare.list')))));
  overlay.append(back);
  back.querySelector('.btn:not(.sec)').focus();
}
// 'Import playlist…': a podcast list becomes a playlist; podcasts not subscribed are loaded for it (not subscribed). Reports the episodes
// found and how many are missing.
async function importPlaylist() {
  const r = await api.playlists.import().catch((e) => ({ error: String(e) }));
  if (!r) return;
  if (r.error) { toast(t('plShare.notList')); return; }
  if (!r.id) { toast(t('plShare.none')); return; }
  toast(t('plShare.imported', { n: r.n, name: r.name }) + (r.nMissing ? ' ' + t('plShare.missing', { n: r.nMissing }) : ''), 8000);
  go({ name: 'playlist', id: r.id });
}
function playlistMenu(p, x, y) {
  popup(x, y, [
    { label: t('pl.play'), icon: 'play', run: () => playPlaylist(p) },
    ...(p.rules ? [{ label: t('smart.edit'), icon: 'sliders', run: () => openSmartEditor(p) }] : []),
    { label: t('pl.rename'), icon: 'playlist', run: () => renamePlaylist(p) },
    { label: t('plShare.menu'), icon: 'share', run: () => sharePlaylist(p) },
    '-',
    { label: t('pl.delete'), icon: 'trash', run: () => deletePlaylist(p, false) },
  ]);
}
// Menu 'Add to playlist': the playlists (a check mark at the ones that contain the episode already is not needed - adding twice is
// reported) and 'New playlist…', which asks for a name and creates the playlist with this episode
async function playlistPicker(e, x, y, keep) {
  // (smart playlists fill themselves - episodes cannot be added to them by hand)
  const list = (await api.playlists.list()).filter((p) => !p.rules);
  popup(x, y, [
    ...list.map((p) => ({ label: `${p.name} (${p.n})`, icon: 'playlist', run: async () => { toast(t((await api.playlists.add(p.id, e.id)) ? 'pl.added' : 'pl.already', { n: p.name })); } })),
    ...(list.length ? ['-'] : []),
    { label: t('pl.new'), icon: 'plus', run: async () => {
      const name = await askName(t('pl.newTitle'), t('pl.defaultName'), t('pl.create')); if (!name) return;
      await api.playlists.create(name, [e.id]); toast(t('pl.created', { n: name }));
    } },
  ]);
}
/* ---------- Smart playlists (see smartlist.rs) ---------- */
// The kinds of rules in the order of the menu, and the value a new rule of each kind starts with
const SMART_KINDS = ['state', 'shows', 'groups', 'cats', 'langs', 'downloaded', 'saved', 'rating', 'note', 'minDur', 'maxDur', 'age', 'text'];
const SMART_START = { state: 'unplayed', shows: [], groups: [], cats: [], langs: [], downloaded: true, saved: true, rating: 4, note: true, minDur: 10, maxDur: 30, age: 7, text: '' };
// kinds whose value is a list of check boxes (shown below the line of the rule)
const SMART_LISTS = ['shows', 'groups', 'cats', 'langs'];
const SMART_SORTS = ['newest', 'oldest', 'shortest', 'longest', 'show'];
// Editor of a smart playlist: p = the playlist to change, or null for a new one. Name (only when new), 'all rules' / 'at least one
// rule', the rules (each: kind, value, remove), sort order and highest number. Below the number and length of the episodes the rules
// find now, updated while editing. Saving creates the playlist (and opens it) or stores the new rules.
async function openSmartEditor(p) {
  closeOverlay();
  const r = p && p.rules ? JSON.parse(JSON.stringify(p.rules)) : { match: 'all', conds: [{ k: 'state', v: 'unplayed' }], sort: 'newest', limit: 0 };
  const sel = (opts, value, onchange, label) => {
    const el = h('select', { class: 'sel inp', 'aria-label': label }, opts.map(([v, l]) => h('option', { value: String(v), ...(String(v) === String(value) ? { selected: '' } : {}) }, l)));
    el.onchange = () => onchange(el.value);
    return el;
  };
  const numInp = (value, max, onchange, label) => {
    const el = h('input', { class: 'inp sm-num', type: 'number', min: '0', max: String(max), step: '1', value: String(value), 'aria-label': label });
    el.oninput = () => onchange(Math.max(0, Math.min(max, Math.round(+el.value || 0))));
    return el;
  };
  // a list of check boxes (podcasts, categories, languages); the rule holds the chosen values
  const checks = (c, items, label) => h('div', { class: 'sm-box', role: 'group', 'aria-label': label }, items.length ? items.map(([v, l]) => {
    const cb = h('input', { type: 'checkbox', ...(c.v.includes(v) ? { checked: '' } : {}) });
    cb.onchange = () => { c.v = cb.checked ? [...c.v, v] : c.v.filter((x) => x !== v); changed(); };
    return h('label', { class: 'chk' }, cb, h('span', null, l));
  }) : h('div', { class: 'ro' }, t('smart.nothing')));
  const kindName = (k) => t('smart.k.' + k);
  // the value control of a rule
  const valueOf = (c) => {
    const name = kindName(c.k);
    switch (c.k) {
      case 'state': return sel(['unplayed', 'played', 'started', 'new'].map((v) => [v, t('smart.s.' + v)]), c.v, (v) => { c.v = v; changed(); }, name);
      case 'downloaded': case 'saved': case 'note': return sel([['true', t('smart.yes')], ['false', t('smart.no')]], c.v, (v) => { c.v = v === 'true'; changed(); }, name);
      case 'minDur': case 'maxDur': return h('span', { class: 'sm-unit' }, numInp(c.v, 1440, (v) => { c.v = v; changed(); }, name), t('smart.minutes'));
      case 'age': return h('span', { class: 'sm-unit' }, numInp(c.v, 3650, (v) => { c.v = v; changed(); }, name), t('smart.days'));
      case 'rating': return sel([1, 2, 3, 4, 5].map((n) => [n, t('fav.atLeast', { n })]), c.v, (v) => { c.v = +v; changed(); }, name);
      case 'text': { const el = h('input', { class: 'inp', type: 'text', value: c.v, spellcheck: 'false', 'aria-label': name }); el.oninput = () => { c.v = el.value; changed(); }; return el; }
      case 'shows': return checks(c, [...state.shows].sort((a, b) => a.title.localeCompare(b.title, LOC)).map((s) => [s.feed_url, s.title]), name);
      case 'cats': return checks(c, filterCats(), name);
      case 'groups': return checks(c, showGroups().map(([g]) => [g, g]), name);
      case 'langs': return checks(c, filterLangs(), name);
    }
    return null;
  };
  const rulesHost = h('div', { class: 'sm-rules' });
  const drawRules = () => {
    rulesHost.replaceChildren(...r.conds.map((c, k) => h('div', { class: 'sm-rule' },
      h('div', { class: 'sm-line' },
        sel(SMART_KINDS.map((x) => [x, kindName(x)]), c.k, (x) => { r.conds[k] = { k: x, v: JSON.parse(JSON.stringify(SMART_START[x])) }; drawRules(); changed(); }, t('smart.kind')),
        ...(SMART_LISTS.includes(c.k) ? [] : [valueOf(c)]),
        h('button', { class: 'icon-btn', title: t('smart.remove'), 'aria-label': t('smart.remove'), html: icon('close', 16), onclick: () => { r.conds.splice(k, 1); drawRules(); changed(); } })),
      SMART_LISTS.includes(c.k) ? valueOf(c) : null)));
    if (!r.conds.length) rulesHost.append(h('div', { class: 'ro' }, t('smart.noRules')));
  };
  // number and length of what the rules find now (a little after the last change)
  const preview = h('div', { class: 'ro sm-preview', 'aria-live': 'polite' });
  let timer = 0, seq = 0;
  const changed = () => {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      const my = ++seq, x = await api.playlists.preview(r).catch(() => null);
      if (my === seq && x) preview.textContent = t('smart.now', { x: [t('info.epsCount', { n: x.n }), x.secs ? fmtDur(x.secs) : ''].filter(Boolean).join(' · ') });
    }, 250);
  };
  const name = h('input', { class: 'inp', type: 'text', value: t('smart.defaultName'), spellcheck: 'false', 'aria-label': t('smart.name') });
  const save = async () => {
    if (p) { await api.playlists.setRules(p.id, r); closeOverlay(); toast(t('smart.saved')); return; }
    const n = name.value.trim() || t('smart.defaultName');
    const id = await api.playlists.createSmart(n, r);
    closeOverlay(); toast(t('pl.created', { n })); go({ name: 'playlist', id });
  };
  const fld = (label, ctl) => h('div', { class: 'fld' }, h('label', null, label), ctl);
  const sheet = h('div', { class: 'sheet export smart', role: 'dialog', 'aria-label': p ? t('smart.editTitle') : t('smart.newTitle') },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
    h('h2', null, p ? t('smart.editTitle') : t('smart.newTitle')),
    h('div', { class: 'set-ver left' }, t('smart.hint')),
    p ? null : fld(t('smart.name'), name),
    fld(t('smart.match'), sel([['all', t('smart.all')], ['any', t('smart.any')]], r.match, (v) => { r.match = v; changed(); }, t('smart.match'))),
    rulesHost,
    h('button', { class: 'btn sec sm-add', onclick: () => { if (r.conds.length >= 20) return; r.conds.push({ k: 'state', v: 'unplayed' }); drawRules(); changed(); } }, ic('plus', 16), t('smart.add')),
    h('div', { class: 'sm-two' },
      fld(t('smart.sort'), sel(SMART_SORTS.map((v) => [v, t('smart.sort.' + v)]), r.sort, (v) => { r.sort = v; changed(); }, t('smart.sort'))),
      fld(t('smart.limit'), h('span', { class: 'sm-unit' }, numInp(r.limit || 0, 1000, (v) => { r.limit = v; changed(); }, t('smart.limit')), t('smart.limitHint')))),
    preview,
    h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: closeOverlay }, t('info.cancel')), h('button', { class: 'btn', onclick: save }, p ? t('pl.save') : t('pl.create'))));
  drawRules(); changed();
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) closeOverlay(); } }, sheet));
  (p ? sheet.querySelector('select') : name).focus();
  if (!p) name.select();
}

// Small dialogs: a name (resolves to the trimmed text or null) and a confirmation (true / false); Esc / Cancel = null / false
function askName(title, value, okLabel) {
  return new Promise((resolve) => {
    closeOverlay();
    const inp = h('input', { class: 'inp', type: 'text', value: value || '', spellcheck: 'false' });
    let back;
    const done = (v) => { back.remove(); obs.disconnect(); resolve(v); };
    const ok = () => { const v = inp.value.trim(); if (v) done(v); };
    inp.addEventListener('keydown', (ev) => { if (ev.key === 'Enter') ok(); });
    back = h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target === back) done(null); } },
      h('div', { class: 'sheet confirm', role: 'dialog' }, h('h2', null, title), inp,
        h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: () => done(null) }, t('info.cancel')), h('button', { class: 'btn', onclick: ok }, okLabel))));
    // (Esc empties the overlay: then this dialog counts as cancelled)
    const obs = new MutationObserver(() => { if (!back.isConnected) { obs.disconnect(); resolve(null); } });
    overlay.append(back); obs.observe(overlay, { childList: true });
    inp.focus(); inp.select();
  });
}
function askConfirm(title, text, okLabel) {
  return new Promise((resolve) => {
    closeOverlay();
    let back;
    const done = (v) => { obs.disconnect(); back.remove(); resolve(v); };
    back = h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target === back) done(false); } },
      h('div', { class: 'sheet confirm', role: 'alertdialog' }, h('h2', null, title), h('div', { class: 'ro' }, text),
        h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: () => done(false) }, t('info.cancel')), h('button', { class: 'btn', onclick: () => done(true) }, okLabel))));
    const obs = new MutationObserver(() => { if (!back.isConnected) { obs.disconnect(); resolve(false); } });
    overlay.append(back); obs.observe(overlay, { childList: true });
    back.querySelector('.btn:not(.sec)').focus();
  });
}
// Ends the virtual lists inside a part of a view that is drawn again (e.g. 'Up next' in 'Now playing')
function disposeLists(host) {
  state.lists = state.lists.filter((l) => { if (l.host && host.contains(l.host)) { l.destroy(); return false; } return true; });
}

// Context menus and detail windows. Everything appears in the #overlay layer above the UI.
/* ================= Menus & details ================= */
// A click next to a window/menu or the Esc key closes the layer
const overlay = $('#overlay');
function closeOverlay() { overlay.replaceChildren(); }
overlay.addEventListener('mousedown', (e) => { if (e.target === overlay) closeOverlay(); });
// Esc closes windows and menus
document.addEventListener('keydown', (e) => { if (e.key === 'Escape') closeOverlay(); });
// Shows a context menu at position x/y. items: { label, icon, run } or '-' for a separator. The menu stays within the visible area.
function popup(x, y, items) {
  closeOverlay();
  // (role menu/menuitem: screen readers announce a menu; a11y.js adds the arrow keys and focuses the first entry)
  const m = h('div', { class: 'menu', role: 'menu' });
  for (const it of items) {
    if (it === '-') { m.append(h('hr', { role: 'separator' })); continue; }
    m.append(h('button', { role: 'menuitem', tabindex: '-1', onclick: () => { closeOverlay(); it.run(); } }, it.icon ? ic(it.icon, 16) : null, it.label));
  }
  overlay.append(m);
  const r = m.getBoundingClientRect();
  m.style.left = Math.max(8, Math.min(x, innerWidth - r.width - 8)) + 'px';
  m.style.top = Math.max(8, Math.min(y, innerHeight - r.height - 8)) + 'px';
  return m;
}
/* ---------- Notes of episodes (since 3.4.1) ---------- */
// Field for the own note of an episode (episode window, 'Now playing'): saved by itself a moment after typing stops and when the field
// is left; a short message read by screen readers confirms it. The lists mark episodes with a note (has_note).
function noteBox(e) {
  const ta = h('textarea', { class: 'inp note-ta', rows: '2', maxlength: '5000', placeholder: t('note.ph') });
  ta.value = e.note || '';
  const status = h('span', { class: 'note-st', 'aria-live': 'polite' });
  let timer = 0, saved = ta.value.trim();
  const save = async () => {
    clearTimeout(timer);
    const v = ta.value.trim();
    if (v === saved) return;
    saved = v;
    await api.eps.setNote(e.id, v);
    e.note = v;
    patchEpisode(e.id, { has_note: v ? 1 : 0 });
    status.textContent = t('note.saved');
  };
  ta.oninput = () => { status.textContent = ''; clearTimeout(timer); timer = setTimeout(save, 800); };
  ta.onblur = save;
  return h('div', { class: 'note-box' }, h('label', { class: 'note-l' }, h('span', null, ic('note', 14), t('note.label')), ta), status);
}
// Context menu 'Add note…' / 'Edit note…': the note in a small window (Ctrl/Cmd+Enter saves; an empty text removes the note)
async function editNote(e) {
  const full = await api.eps.get(e.id); if (!full) return;
  const v = await askNote(t('note.title', { t: full.title }), full.note || '', { max: 5000, ph: t('note.ph') });
  if (v === null) return;
  await api.eps.setNote(e.id, v);
  patchEpisode(e.id, { has_note: v ? 1 : 0 });
  toast(v ? t('note.saved') : t('note.removed'));
}
/* ---------- Groups of the podcasts (since 3.4.1, see groups.rs) ---------- */
// Window 'Groups of …' (context menu of a podcast): a check box per existing group, a field for a new one; saving stores the checked ones
function openGroupPicker(s) {
  closeOverlay();
  const chosen = new Set(s.groups || []);
  const names = showGroups().map(([g]) => g);
  const box = h('div', { class: 'sm-box grp-box', role: 'group', 'aria-label': t('grp.title') });
  const paint = () => box.replaceChildren(...(names.length ? names.map((g) => {
    const cb = h('input', { type: 'checkbox', ...(chosen.has(g) ? { checked: '' } : {}) });
    cb.onchange = () => { if (cb.checked) chosen.add(g); else chosen.delete(g); };
    return h('label', { class: 'chk' }, cb, h('span', null, g));
  }) : [h('div', { class: 'ro' }, t('grp.none'))]));
  const inp = h('input', { class: 'inp', type: 'text', maxlength: '60', placeholder: t('grp.new'), 'aria-label': t('grp.new') });
  // (the same cleaning as groups::clean_name in the core: no commas or slashes, single spaces; an existing name in another case is used)
  const add = () => {
    const g = inp.value.replace(/[,/]/g, ' ').replace(/\s+/g, ' ').trim(); if (!g) return;
    const same = names.find((x) => x.toLowerCase() === g.toLowerCase());
    if (!same) names.push(g);
    chosen.add(same || g); inp.value = ''; paint(); inp.focus();
  };
  inp.addEventListener('keydown', (ev) => { if (ev.key === 'Enter') { ev.preventDefault(); add(); } });
  const save = async () => {
    if (inp.value.trim()) add();
    await api.groups.set(s.id, names.filter((g) => chosen.has(g)));
    closeOverlay(); await loadShows(); toast(t('grp.saved'));
    if (state.route && ['shows', 'show'].includes(state.route.name)) rerender();
  };
  paint();
  const sheet = h('div', { class: 'sheet export grp', role: 'dialog', 'aria-label': t('grp.ofShow', { t: s.title }) },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
    h('h2', null, t('grp.ofShow', { t: s.title })), box,
    h('div', { class: 'grp-new' }, inp, h('button', { class: 'btn sec', onclick: add }, ic('plus', 16), t('grp.add'))),
    h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: closeOverlay }, t('info.cancel')), h('button', { class: 'btn', onclick: save }, t('info.save'))));
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) closeOverlay(); } }, sheet));
  inp.focus();
}
// Window 'Manage groups' (button at the end of the group row): rename (merges with a group of the new name) and delete each group
function openGroupManager() {
  closeOverlay();
  const list = h('div', { class: 'grp-list' });
  const after = async (msg) => { toast(msg); await loadShows(); if (state.route && state.route.name === 'shows') rerender(); paint(); };
  const paint = () => {
    const gs = showGroups();
    list.replaceChildren(...(gs.length ? gs.map(([g, n]) => {
      const inp = h('input', { class: 'inp', type: 'text', maxlength: '60', value: g, 'aria-label': t('grp.rename', { g }) });
      let busy = false;
      const rename = async () => {
        const v = inp.value.trim();
        if (busy || !v || v === g) { if (!v) inp.value = g; return; }
        busy = true; await api.groups.rename(g, v); after(t('grp.renamed'));
      };
      inp.addEventListener('keydown', (ev) => { if (ev.key === 'Enter') { ev.preventDefault(); rename(); } });
      inp.addEventListener('change', rename);
      return h('div', { class: 'grp-item' }, inp, h('span', { class: 'grp-n' }, t('disc.count', { n })),
        h('button', { class: 'icon-btn', title: t('grp.delete'), 'aria-label': t('grp.delete') + ': ' + g, html: icon('trash', 16), onclick: async () => { await api.groups.delete(g); after(t('grp.deleted', { g })); } }));
    }) : [h('div', { class: 'ro' }, t('grp.empty'))]));
  };
  paint();
  const sheet = h('div', { class: 'sheet export grp', role: 'dialog', 'aria-label': t('grp.manage') },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
    h('h2', null, t('grp.manage')), h('div', { class: 'set-hint flat' }, t('grp.manageHint')), list,
    h('div', { class: 'btns end' }, h('button', { class: 'btn', onclick: closeOverlay }, t('set.close'))));
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) closeOverlay(); } }, sheet));
}
/* ---------- Other versions of the media file (since 3.4.2, see alternates.rs) ---------- */
// The file actually played and downloaded: another version if the user chose one or the setting 'altPref' picks one, else the feed's file
const fileUrl = (e) => (e && (e.media_url || e.audio_url)) || '';
// Short name of a format from its MIME type / codecs ('audio/opus' -> 'Opus')
function altFormat(v) {
  const k = String(v.type || '').toLowerCase(), c = String(v.codecs || '').toLowerCase();
  if (c.includes('opus') || k.includes('opus')) return 'Opus';
  if (k.includes('mpeg') && !k.startsWith('video')) return 'MP3';
  if (k.includes('aac') || k.includes('mp4a') || k === 'audio/mp4' || k === 'audio/x-m4a') return 'AAC';
  if (k.includes('ogg') || c.includes('vorbis')) return 'Ogg';
  if (k.includes('flac')) return 'FLAC';
  if (v.video || k.startsWith('video')) return t('d.video');
  return k.split('/')[1] ? k.split('/')[1].toUpperCase() : '';
}
// Label of a version in the choice of the episode window: own name of the feed, format, bit rate, picture height, size, language
function altLabel(v) {
  const parts = [v.main ? t('alt.main') : v.title || altFormat(v)];
  const det = [v.main || v.title ? altFormat(v) : '', v.bitrate ? Math.round(v.bitrate / 1000) + ' kbit/s' : '', v.height ? v.height + 'p' : '',
    v.len ? fmtBytes(v.len) : '', v.lang ? langName(v.lang) : ''].filter(Boolean);
  return parts[0] + (det.length ? ' (' + det.join(' · ') + ')' : '') + (v.playable === false ? ' – ' + t('alt.unplayable') : '');
}
// Choice of the version in the episode window (only if the feed offers several); filled in when the versions are loaded
function altRow(e) {
  const host = h('div', { class: 'alt-row hidden' });
  api.eps.alternates(e.id).then((r) => {
    if (!r || !host.isConnected || !r.versions || r.versions.length < 2) return;
    const cur = r.versions.find((v) => v.current) || r.versions[0];
    const id = 'alt-' + e.id;
    const sel = h('select', { class: 'sel', id, onchange: async (ev) => {
      const res = await api.eps.setAlt(e.id, ev.target.value);
      const now = res && res.versions && res.versions.find((v) => v.current);
      if (now) e.media_url = now.main ? '' : now.url;
      toast(t('alt.saved') + (e.dl_state === 'done' ? ' ' + t('alt.dlHint') : ''));
      // (the episode playing: the next start uses the new file)
      if (state.ep && state.ep.id === e.id) state.ep.media_url = e.media_url;
    } },
    h('option', { value: '', ...(r.choice ? {} : { selected: '' }) }, t('alt.auto', { v: altLabel({ ...cur, playable: true }) })),
    r.versions.map((v) => h('option', { value: v.url, ...(r.choice === v.url ? { selected: '' } : {}), ...(v.playable === false ? { disabled: '' } : {}) }, altLabel(v))));
    host.replaceChildren(h('label', { class: 'alt-l', for: id }, ic('download', 14), t('alt.label')), sel);
    host.classList.remove('hidden');
  }).catch(() => {});
  return host;
}

/* ---------- Transcripts made on this device (since 3.4.2, see whisper.rs; desktop only) ---------- */
// State of the transcription: availability, models and the jobs { id -> { state, progress } }; the model being downloaded
const trLocal = { status: null, jobs: new Map(), modelDl: null };
const trSupported = () => !MOBILE && !!(trLocal.status && trLocal.status.supported);
async function loadTrStatus() {
  if (MOBILE) return null;
  try {
    trLocal.status = await api.tr.status();
    trLocal.jobs = new Map(trLocal.status.jobs.map((j) => [j.id, j]));
    if (trLocal.status.downloading && !trLocal.modelDl) trLocal.modelDl = { name: trLocal.status.downloading, received: 0, total: 0 };
  } catch { trLocal.status = null; }
  return trLocal.status;
}
// Text of the button of an episode: make a transcript / its progress (a click then cancels)
function trJobText(id) {
  const j = trLocal.jobs.get(id);
  if (!j) return t('ltr.make');
  if (j.state === 'queued') return t('ltr.queued');
  if (j.state === 'loading') return t('ltr.loading', { p: j.progress || 0 });
  return t('ltr.running', { p: j.progress || 0 });
}
function paintTrButtons(id) {
  document.querySelectorAll('[data-trjob="' + id + '"]').forEach((b) => {
    const busy = trLocal.jobs.has(id);
    b.replaceChildren(ic(busy ? 'close' : 'transcript', 16), trJobText(id));
    b.title = busy ? t('ltr.cancel') : t('ltr.makeHint');
  });
}
// Button 'Make transcript' of an episode without a transcript (episode window, 'Now Playing')
function trButton(e) {
  const b = h('button', { class: 'btn sec', 'data-trjob': e.id, onclick: () => (trLocal.jobs.has(e.id) ? api.tr.cancel(e.id) : startLocalTr(e)) });
  paintTrButtons(e.id);
  requestAnimationFrame(() => paintTrButtons(e.id));
  return b;
}
// Starts the transcription of an episode; without a model the settings open at the tab 'Transcripts'
async function startLocalTr(e) {
  const st = await loadTrStatus();
  if (!st || !st.supported) { toast(t('ltr.unsupported')); return; }
  const m = st.models.find((x) => x.name === st.model);
  if (!m || !m.installed) { toast(t('ltr.needModel')); settingsTab = 'tr'; openSettings(); return; }
  if (await api.tr.start(e.id)) toast(t('ltr.started'));
}
// The transcript of an episode changed (made or deleted): forget the cached extras and draw the places showing it again
function trChanged(id) {
  xcache.delete(id);
  if (panel.open && panel.epId === id) renderPanel();
  if (state.ep && state.ep.id === id) refreshExtras();
  if (state.route && state.route.name === 'nowplaying' && state.ep && state.ep.id === id) rerender();
}
// Line above a transcript made on this device: where it comes from, and deleting it
function localTrNote(tr, id) {
  if (!tr.local) return null;
  return h('div', { class: 'tr-note tr-local' }, t('ltr.note', { m: tr.model || 'Whisper' }),
    h('button', { class: 'btn sec sm', onclick: async () => {
      if (!(await askConfirm(t('ltr.delTitle'), t('ltr.delText'), t('ltr.del')))) return;
      await api.tr.delete(id); trChanged(id); toast(t('ltr.deleted'));
    } }, t('ltr.del')));
}
api.on('tr:job', (d) => {
  if (['done', 'error', 'cancel'].includes(d.state)) trLocal.jobs.delete(d.id); else trLocal.jobs.set(d.id, d);
  paintTrButtons(d.id);
  if (trPaint) trPaint();
  if (d.state === 'done') { toast(t('ltr.done')); trChanged(d.id); }
  else if (d.state === 'error') toast(t('ltr.error', { e: d.error === 'no speech' ? t('ltr.noSpeech') : d.error || '' }));
});
api.on('tr:model', (d) => {
  if (d.state === 'loading') trLocal.modelDl = d;
  else {
    trLocal.modelDl = null;
    if (d.state === 'done') toast(t('ltr.modelDone', { m: d.name }));
    else if (d.state === 'error') toast(t('ltr.modelErr'));
  }
  loadTrStatus().then(() => { if (trPaint) trPaint(); });
});
// (known from the start, so that the context menus of the episodes can offer it)
loadTrStatus();
// Languages offered for the speech (besides 'recognise' and 'language of the podcast'): the languages of the UI and a few more
const TR_LANGS = ['de', 'en', 'fr', 'es', 'it', 'nl', 'pt', 'pl', 'cs', 'sk', 'da', 'sv', 'no', 'cy', 'tr', 'ru', 'uk', 'ja', 'zh'];
// Tab 'Transcripts' of the settings: models (download, use, delete), language, transcribing new downloads by themselves
let trPaint = null;
async function trSection() {
  const box = h('div');
  const paint = () => {
    const st = trLocal.status;
    if (!st || !st.supported) { box.replaceChildren(h('div', { class: 'set-hint' }, t(MOBILE ? 'ltr.mobile' : 'ltr.unsupported'))); return; }
    const dl = trLocal.modelDl;
    const models = h('div', { class: 'tr-models', role: 'list' }, st.models.map((m) => {
      const using = st.model === m.name && m.installed;
      const loading = dl && dl.name === m.name;
      const ctl = loading
        ? [h('span', { class: 'tr-mh', role: 'status' }, dl.total ? t('ltr.modelLoading', { p: Math.floor((dl.received / dl.total) * 100) }) : t('ch.loading')),
          h('button', { class: 'btn sec sm', onclick: () => api.tr.cancelModel() }, t('ltr.cancel'))]
        : m.installed
          ? [using ? h('span', { class: 'tr-using' }, ic('check', 14), t('ltr.inUse')) : h('button', { class: 'btn sec sm', onclick: async () => { await saveSetting({ trModel: m.name }); await loadTrStatus(); paint(); } }, t('ltr.use')),
            h('button', { class: 'btn sec sm', onclick: async () => { trLocal.status = await api.tr.deleteModel(m.name); SET.trModel = trLocal.status.model; paint(); } }, t('ltr.del'))]
          : [h('button', { class: 'btn sec sm', ...(dl ? { disabled: '' } : {}), onclick: async () => { if (await api.tr.getModel(m.name)) { trLocal.modelDl = { name: m.name, received: 0, total: m.size }; paint(); } } }, t('ltr.get'))];
      return h('div', { class: 'tr-model' + (using ? ' on' : ''), role: 'listitem' },
        h('div', { class: 'tr-mn' }, h('b', null, t('ltr.m.' + m.name)), h('span', { class: 'tr-mh' }, fmtBytes(m.size) + ' · ' + t('ltr.m.' + m.name + 'Hint'))), h('div', { class: 'tr-mc' }, ctl));
    }));
    const langSel = h('select', { class: 'sel', id: 'tr-lang', onchange: (ev) => saveSetting({ trLang: ev.target.value }) },
      [['auto', t('ltr.langAuto')], ['show', t('ltr.langShow')], ...TR_LANGS.map((c) => [c, langName(c)])].map(([v, l]) => h('option', { value: v, ...((SET.trLang || 'auto') === v ? { selected: '' } : {}) }, l)));
    const jobs = [...trLocal.jobs.values()];
    box.replaceChildren(
      h('div', { class: 'set-hint' }, t('ltr.intro')),
      h('h3', { class: 'set-h' }, t('ltr.models')), models,
      h('div', { class: 'set-row' }, h('label', { class: 'set-l', for: 'tr-lang' }, t('ltr.lang')), langSel),
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.trAuto ? { checked: '' } : {}), onchange: (ev) => saveSetting({ trAuto: ev.target.checked }) }), t('ltr.auto')),
      h('div', { class: 'set-hint' }, t('ltr.autoHint')),
      ...(jobs.length ? [h('div', { class: 'set-hint', role: 'status' }, t('ltr.jobs', { n: jobs.length }))] : []));
  };
  await loadTrStatus();
  trPaint = paint;
  paint();
  return box;
}

/* ---------- Ratings (since 3.4.0) ---------- */
// Own rating of an episode with 1-5 stars (0 = none); stored in the core (synchronised), shown in the lists and in 'Favorites'
async function setRating(e, n) {
  await api.eps.setRating(e.id, n);
  e.rating = n;
  patchEpisode(e.id, { rating: n });
  // (star widgets of the same episode elsewhere on screen follow)
  document.querySelectorAll('.stars').forEach((w) => w._sync && w._sync(e.id, n));
  toast(n ? t('rate.label') + ': ' + t('rate.n', { n }) : t('rate.removed'));
}
// Five stars as a radio group (episode window, 'Now playing'): a click chooses, a click on the chosen star removes the rating; the arrow
// keys move between the stars (and choose), as usual for a radio group. Screen readers read e.g. 'Rating, 4 of 5 stars, selected'.
function starWidget(e) {
  const box = h('div', { class: 'stars', role: 'radiogroup', 'aria-label': t('rate.label') });
  const btns = [1, 2, 3, 4, 5].map((n) => h('button', { class: 'star', role: 'radio', 'aria-label': t('rate.n', { n }), title: t('rate.n', { n }), html: icon('star', 20),
    onclick: () => setRating(e, n === e.rating ? 0 : n),
    onkeydown: (ev) => {
      const d = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[ev.key];
      if (!d) return;
      ev.preventDefault();
      const k = Math.max(1, Math.min(5, n + d));
      btns[k - 1].focus();
      if (k !== e.rating) setRating(e, k);
    } }));
  const paint = () => btns.forEach((b, k) => {
    const n = k + 1, r = e.rating || 0;
    b.classList.toggle('on', n <= r);
    b.setAttribute('aria-checked', String(n === r));
    b.tabIndex = (r ? n === r : n === 1) ? 0 : -1;
  });
  box._sync = (id, n) => { if (id === e.id) { e.rating = n; paint(); } };
  box.append(...btns);
  paint();
  return box;
}
// Menu 'Rate': 5 ... 1 stars and (if rated) remove the rating; the current rating is marked
function ratePicker(e, x, y) {
  const m = popup(x, y, [
    ...[5, 4, 3, 2, 1].map((n) => ({ label: '★'.repeat(n) + '☆'.repeat(5 - n) + '  ' + t('rate.n', { n }), icon: n === e.rating ? 'check' : null, run: () => setRating(e, n) })),
    ...(e.rating > 0 ? ['-', { label: t('rate.remove'), icon: 'close', run: () => setRating(e, 0) }] : []),
  ]);
  m.setAttribute('aria-label', t('rate.menu'));
}
/* ---------- Putting new episodes into 'Up next' (since 3.4.0, see updater::auto_queue) ---------- */
// The modes of shows.auto_queue (index = value) and the allowed highest sizes of 'Up next' (setting queueMax, 0 = no limit)
const AQ_MODES = ['off', 'end', 'top'];
const QUEUE_MAX = [10, 25, 50, 100, 200, 500];
// Menu of a show: no / at the end / at the top (the current mode is marked)
function autoQueuePicker(s, x, y) {
  const m = popup(x, y, AQ_MODES.map((k, v) => ({ label: t('aq.' + k), icon: v === (s.auto_queue || 0) ? 'check' : null, run: async () => {
    await api.shows.setAutoQueue(s.id, v);
    s.auto_queue = v;
    toast(t('aq.saved', { t: s.title, v: t('aq.' + k) }));
  } })));
  m.setAttribute('aria-label', t('aq.label'));
}
// Context menu of an episode (play, add to / remove from 'Up next', playlist, save, mark as played, download, go to show, details); extra = entries of the
// list it is shown in (they come first)
function epMenu(e, x, y, extra, play) {
  const q = state.queueIds.has(e.id);
  popup(x, y, [
    ...(extra && extra.length ? [...extra, '-'] : []),
    { label: t('m.play'), icon: 'play', run: () => (play ? play(e) : playEpisode(e.id)) },
    { label: q ? t('m.removeQ') : t('m.addQ'), icon: 'queue', run: () => (q ? queueRemove(e.id) : queueAdd(e.id, false)) },
    { label: t('m.toPlaylist'), icon: 'playlist', run: () => playlistPicker(e, x, y) },
    '-',
    { label: e.saved ? t('m.unsave') : t('m.save'), icon: 'bookmark', run: async () => { await api.eps.setSaved(e.id, !e.saved); patchEpisode(e.id, { saved: e.saved ? 0 : 1 }); } },
    { label: e.rating > 0 ? t('rate.label') + ': ' + t('rate.n', { n: e.rating }) : t('rate.menu'), icon: 'star', run: () => ratePicker(e, x, y) },
    { label: e.has_note ? t('note.edit') : t('note.add'), icon: 'note', run: () => editNote(e) },
    { label: t('notes.exportEp'), icon: 'note', run: () => exportNotes('ep', e.id) },
    // (reminder 'Listen later', since 3.5.5: choose a time - or remove the one set)
    state.reminders.has(e.id) ? { label: t('rem.clear', { d: fmtDateTime(state.reminders.get(e.id)) }), icon: 'clock', run: () => clearReminder(e.id) }
      : { label: t('rem.menu'), icon: 'clock', run: () => remindPicker(e, x, y) },
    // (desktop: a transcript made on this device, for an episode whose feed has none - see whisper.rs)
    ...(trSupported() ? [{ label: trLocal.jobs.has(e.id) ? t('ltr.cancel') : t('ltr.menu'), icon: 'transcript', run: async () => {
      if (trLocal.jobs.has(e.id)) { api.tr.cancel(e.id); return; }
      const x = await loadExtras(e.id);
      if (x && x.transcript) { toast(t(x.localTr ? 'ltr.hasLocal' : 'ltr.hasFeed')); return; }
      startLocalTr(e);
    } }] : []),
    ...(e.dl_state && !isLocalEp(e) ? [{ label: e.dl_keep ? t('m.unkeep') : t('m.keep'), icon: 'pin', run: async () => { await api.eps.setKeep(e.id, !e.dl_keep); patchEpisode(e.id, { dl_keep: e.dl_keep ? 0 : 1 }); } }] : []),
    { label: e.played ? t('m.markUnplayed') : t('m.markPlayed'), icon: 'check', run: async () => { await api.eps.setPlayed(e.id, !e.played); patchEpisode(e.id, { played: e.played ? 0 : 1, position: 0 }); } },
    ...(isLocalEp(e) ? [] : [e.dl_state === 'done' ? { label: t('m.delDl'), icon: 'trash', run: () => api.dl.remove(e.id) } : { label: t('m.dl'), icon: 'download', run: () => api.dl.start(e.id) }]),
    '-',
    { label: t('m.toShow'), icon: 'shows', run: () => go({ name: 'show', id: e.show_id }) },
    ...(isLocalEp(e) ? [] : [{ label: t('share.title'), icon: 'share', run: () => shareEpisode(e.id, state.ep && state.ep.id === e.id ? media.currentTime : 0) }]),
    { label: t('clip.menu'), icon: 'scissors', run: () => openClip(e) },
    { label: t('m.details'), run: () => openEpisode(e.id) },
  ]);
}
// Detail window of an episode with its description (rendered safely) and actions
async function openEpisode(id) {
  const e = await api.eps.get(id);
  if (!e) return;
  closeOverlay();
  const sheet = h('div', { class: 'sheet' },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
    h('div', { class: 'top' }, cover(e.image_url || e.show_image),
      h('div', null,
        h('div', { style: 'color:var(--fg2);font-size:12px;text-transform:uppercase' }, [fmtDate(e.pub_date), e.duration ? fmtMin(e.duration) : '', e.is_video ? t('d.video') : ''].filter(Boolean).join(' · ')),
        h('h2', null, e.title),
        h('div', { class: 'show-link', onclick: () => { closeOverlay(); go({ name: 'show', id: e.show_id }); } }, e.show_title),
        starWidget(e),
        h('div', { class: 'btns' },
          h('button', { class: 'btn', onclick: () => { closeOverlay(); playEpisode(e.id); } }, ic('play', 16), t('ep.play')),
          h('button', { class: 'btn sec', onclick: () => { queueAdd(e.id, false); } }, ic('queue', 16), t('d.later')),
          h('button', { class: 'btn sec', onclick: (ev) => { const r = ev.currentTarget.getBoundingClientRect(); playlistPicker(e, r.left, r.bottom + 4, true); } }, ic('playlist', 16), t('d.toPlaylist')),
          isLocalEp(e) ? null : h('button', { class: 'btn sec', onclick: () => api.dl.start(e.id) }, ic('download', 16), t('d.dl'))))),
    noteBox(e),
    altRow(e),
    // (place and license of the episode, else those of the podcast are not repeated here)
    metaRow(e),
    h('div', { class: 'rich' }, sanitize(e.description)));
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) closeOverlay(); } }, sheet));
  // Chapters / transcript (open the side panel) and the people of the episode, as soon as known
  const x = await loadExtras(e.id);
  if (!x || !sheet.isConnected) return;
  const btns = sheet.querySelector('.top .btns');
  if (x.chapters || x.maybeChapters) {
    const b = h('button', { class: 'btn sec', onclick: () => { closeOverlay(); openPanel('chapters', e.id); } }, ic('chapters', 16), t('p.chapters'));
    if (!x.chapters) { b.classList.add('hidden'); loadChapters(e.id).then((c) => { if (c.length) b.classList.remove('hidden'); }); }
    btns.append(b);
  }
  if (x.transcript) btns.append(h('button', { class: 'btn sec', onclick: () => { closeOverlay(); openPanel('transcript', e.id); } }, ic('transcript', 16), t('p.transcript')));
  // soundbites of the feed (since 3.5.0): above the description
  if (x.soundbites && x.soundbites.length) sheet.querySelector('.rich').before(h('div', { class: 'sb-box' }, h('div', { class: 'alt-l' }, ic('volume', 14), t('sb.title')), soundbiteList(x.soundbites, e.id)));
  // comments (since 3.5.1): after the description
  if (x.social) sheet.querySelector('.rich').after(h('div', { class: 'cm-box' }, h('div', { class: 'alt-l' }, ic('comment', 14), t('cm.title')), commentsBox(e.id, x.social)));
  // (no transcript: one can be made on this device, see whisper.rs)
  else if (!MOBILE && (trLocal.status || (await loadTrStatus())) && trSupported() && sheet.isConnected) btns.append(trButton(e));
  // (bookmarks of this episode: opens them in the side panel)
  api.bookmarks.ofEp(e.id).then((bms) => { if (bms.length && sheet.isConnected) btns.append(h('button', { class: 'btn sec', onclick: () => { closeOverlay(); openPanel('bookmarks', e.id); } }, ic('flag', 16), t('bm.nInEp', { n: bms.length }))); }).catch(() => {});
  if (x.people.length) sheet.querySelector('.top > div').append(peopleRow(x.people));
}

// Filter of the show overview: language, category, publisher, last update, unplayed episodes. The selection is remembered in the browser storage.
/* ================= Show filter ================= */
// Periods of the filter 'Last updated' in milliseconds
const UPD_MS = { '24h': 864e5, '7d': 7 * 864e5, '1m': 30 * 864e5, '2m': 61 * 864e5, '6m': 182 * 864e5, '1y': 365 * 864e5 };
// Empty filter (show everything)
const newFilter = () => ({ langs: [], cats: [], authors: [], groups: [], upd: 'any', unplayed: false });
// Load the stored filter (if present and readable)
state.filter = newFilter();
try { const f = JSON.parse(localStorage.getItem('showFilter') || 'null'); if (f) state.filter = { ...newFilter(), ...f }; } catch {}
if (!Array.isArray(state.filter.authors)) state.filter.authors = [];
if (!Array.isArray(state.filter.groups)) state.filter.groups = [];
// Save the filter
const saveFilter = () => { try { localStorage.setItem('showFilter', JSON.stringify(state.filter)); } catch {} };
const resetFilter = () => { state.filter = newFilter(); saveFilter(); };
// Is any filter set?
const filterActive = () => { const f = state.filter; return f.langs.length || f.cats.length || f.authors.length || f.groups.length || f.upd !== 'any' || f.unplayed; };
// The own groups of the subscribed podcasts (since 3.4.1, see groups.rs) with the number of podcasts in them, by name: [[name, n]]
const showGroups = () => {
  const m = new Map();
  for (const s of state.shows) for (const g of s.groups || []) m.set(g, (m.get(g) || 0) + 1);
  return [...m].sort((a, b) => a[0].localeCompare(b[0], LOC, { sensitivity: 'base', numeric: true }));
};
// Language name in the UI language (e.g. 'de' -> 'German')
function langName(c) { try { return cap(new Intl.DisplayNames([LOC], { type: 'language' }).of(c) || c); } catch { return c; } }
// Choices: only languages/categories that occur in at least one subscribed podcast
const filterLangs = () => [...new Set(state.shows.map((s) => s.language).filter(Boolean))].map((c) => [c, langName(c)]).sort((a, b) => a[1].localeCompare(b[1], LOC));
// Categories of a show as a list (JSON array in 'cats')
const showCats = (s) => { try { const a = JSON.parse(s.cats); return Array.isArray(a) ? a : []; } catch { return []; } };
const filterCats = () => [...new Set(state.shows.flatMap(showCats))].map((c) => [c, c]).sort((a, b) => a[1].localeCompare(b[1], LOC));
// Publisher (author) of a show; '' = no information
const showAuthor = (s) => String(s.author || '').trim();
// Choices of the publisher filter: the publishers of the subscribed podcasts, sorted by name, and at the end 'No information' (value '')
// if at least one podcast has no publisher
function filterAuthors() {
  const all = new Set(state.shows.map(showAuthor));
  const list = [...all].filter(Boolean).map((a) => [a, a]).sort((a, b) => a[1].localeCompare(b[1], LOC, { sensitivity: 'base', numeric: true }));
  if (all.has('')) list.push(['', t('flt.noAuthor')]);
  return list;
}
// Removes selections that no longer exist and hides the language/category/publisher filter when there is only one value
function pruneFilter() {
  const f = state.filter, l = filterLangs().map((x) => x[0]), c = filterCats().map((x) => x[0]), a = filterAuthors().map((x) => x[0]);
  keepOnly(f.langs, (x) => l.length > 1 && l.includes(x));
  keepOnly(f.cats, (x) => c.length > 1 && c.includes(x));
  keepOnly(f.authors, (x) => a.length > 1 && a.includes(x));
  const g = showGroups().map((x) => x[0]);
  keepOnly(f.groups, (x) => g.includes(x));
}
// Does a show match the filter? All set criteria must apply (AND); within language/category/publisher one hit is enough (OR)
function showPasses(s) {
  const f = state.filter;
  if (f.langs.length && !f.langs.includes(s.language)) return false;
  if (f.cats.length && !showCats(s).some((c) => f.cats.includes(c))) return false;
  if (f.authors.length && !f.authors.includes(showAuthor(s))) return false;
  if (f.groups.length && !(s.groups || []).some((g) => f.groups.includes(g))) return false;
  if (f.upd !== 'any') {
    const age = Date.now() - (s.latest || 0);
    if (f.upd === 'old') { if (age <= 365 * 864e5) return false; }
    else if (!s.latest || age > UPD_MS[f.upd]) return false;
  }
  if (f.unplayed && !(s.unplayed > 0)) return false;
  return true;
}
// Drop-down list with checkboxes below a button (multiple selection); onChange is called on every change
function openChecklist(btn, opts, selected, onChange) {
  closeOverlay();
  const r = btn.getBoundingClientRect();
  const panel = h('div', { class: 'menu chklist' }, opts.map(([v, label]) => h('label', { class: 'chk-i' },
    h('input', { type: 'checkbox', ...(selected.includes(v) ? { checked: '' } : {}), onchange: (ev) => {
      const i = selected.indexOf(v);
      if (ev.target.checked && i < 0) selected.push(v); else if (!ev.target.checked && i >= 0) selected.splice(i, 1);
      onChange();
    } }), label)));
  overlay.append(panel);
  panel.style.left = Math.max(8, Math.min(r.left, innerWidth - panel.offsetWidth - 8)) + 'px';
  panel.style.top = r.bottom + 4 + 'px';
}
// Round drop-down of a filter bar (looks like a filter chip): label = caption, opts = [[value, text]], current = selected value,
// onPick(value) is called on a change (the value arrives as text), cls = optional extra class
function pillSelect(label, opts, current, onPick, cls = '') {
  return h('label', { class: 'fsel' + (cls ? ' ' + cls : '') }, label,
    h('select', { class: 'sel', onchange: (ev) => onPick(ev.target.value) }, opts.map(([v, text]) => h('option', { value: v, ...(String(v) === String(current) ? { selected: '' } : {}) }, text))));
}
// Drop-down 'Sort by' of a filter bar: keys = [[value, translation key]]. It is placed at the right edge of the bar (class sortsel).
function sortSelect(keys, current, onPick) {
  return pillSelect(t('sort.label'), keys.map(([k, key]) => [k, t(key)]), current, onPick, 'sortsel');
}
// Sort orders of the show overview ('latest' = date of the newest episode = 'last updated'); default: by name, ascending
const cmpName = (a, b) => a.title.localeCompare(b.title, LOC, { sensitivity: 'base', numeric: true });
const SHOW_SORTS = {
  nameAsc: cmpName, nameDesc: (a, b) => cmpName(b, a),
  updAsc: (a, b) => (a.latest || 0) - (b.latest || 0) || cmpName(a, b), updDesc: (a, b) => (b.latest || 0) - (a.latest || 0) || cmpName(a, b),
};
let showSort = 'nameAsc';
try { const v = localStorage.getItem('showSort'); if (SHOW_SORTS[v]) showSort = v; } catch {}
// Sort orders of the 'Downloads' view (applied by the database, see the sort orders in db.rs); default: most recently downloaded first.
// 'Release date' is the publication date of the episode.
const DL_SORT_KEYS = [['dlDesc', 'sort.dlDesc'], ['dlAsc', 'sort.dlAsc'], ['titleAsc', 'sort.titleAsc'], ['titleDesc', 'sort.titleDesc'], ['pubDesc', 'sort.pubDesc'], ['pubAsc', 'sort.pubAsc']];
let dlSort = 'dlDesc';
try { const v = localStorage.getItem('dlSort'); if (DL_SORT_KEYS.some((k) => k[0] === v)) dlSort = v; } catch {}
// Removes the entries of the list 'arr' for which keep(entry) is false - in place, because an open checklist keeps working on the same array
// even if the view has been rebuilt in the meantime (the filter lists must therefore never be replaced by new arrays)
function keepOnly(arr, keep) { for (let i = arr.length - 1; i >= 0; i--) if (!keep(arr[i])) arr.splice(i, 1); }
// Button of a filter bar that opens a checklist and shows the number of selected entries
function filterChip(label, opts, selected, onChange) {
  const b = h('button', { class: 'chip' + (selected.length ? ' on' : '') }, label + (selected.length ? ` (${selected.length})` : '') + ' ▾');
  b.onclick = () => openChecklist(b, opts, selected, onChange);
  return b;
}
// Filter of the 'Downloads' view: podcasts, languages and categories (several choices each; a hit in any of them is enough per group) and the played state.
// Plus the played state (a list that may contain 'played' and 'unplayed'; none or both = all episodes). Remembered like the show filter. The choices are the podcasts that currently have downloads.
state.dlFilter = { shows: [], langs: [], cats: [], played: [] };
try { const f = JSON.parse(localStorage.getItem('dlFilter') || 'null'); if (f) state.dlFilter = { ...state.dlFilter, ...f }; } catch {}
const saveDlFilter = () => { try { localStorage.setItem('dlFilter', JSON.stringify(state.dlFilter)); } catch {} };
const dlFilterActive = () => { const f = state.dlFilter; return !!(f.shows.length || f.langs.length || f.cats.length || f.played.length); };

// Discover: settings of the view, remembered in the browser storage. country = country of the charts ('' means the system country),
// searchCountry = country of a search ('all' = all countries), genre = chart category (0 = all), cats = category filter of the search results,
// hideSub = hide subscribed podcasts, sort = sort order
state.disc = { country: '', searchCountry: 'all', genre: 0, lang: '', cats: [], hideSub: false, sort: 'rank' };
try { const d = JSON.parse(localStorage.getItem('discover') || 'null'); if (d) state.disc = { ...state.disc, ...d }; } catch {}
if (!Array.isArray(state.disc.cats)) state.disc.cats = [];
const saveDisc = () => { try { localStorage.setItem('discover', JSON.stringify(state.disc)); } catch {} };
// Top-level podcast categories (genre ids of the Apple directory, same list as GENRES in directory.rs); the names are translations 'genre.<id>'
const DISC_GENRES = [1301, 1321, 1303, 1304, 1483, 1511, 1487, 1512, 1305, 1502, 1310, 1489, 1314, 1533, 1324, 1545, 1318, 1488, 1309];
// [id, translated name] pairs for a list of genre ids, sorted by name
const genreOpts = (ids) => ids.map((g) => [g, t('genre.' + g)]).sort((x, y) => x[1].localeCompare(y[1], LOC));
// Countries offered for charts and search (stores of the Apple directory); the system country is added if it is not in the list
const DISC_COUNTRIES = ['de', 'at', 'ch', 'us', 'gb', 'ie', 'ca', 'au', 'nz', 'fr', 'be', 'lu', 'it', 'es', 'pt', 'nl', 'dk', 'se', 'no', 'fi', 'pl', 'cz', 'sk', 'hu', 'gr', 'tr', 'ro', 'jp', 'kr', 'br', 'mx', 'ar', 'cl', 'co', 'in', 'za', 'il', 'sg', 'ae', 'ph', 'id'];
// Languages of the filter of the charts of all countries (the languages of the countries above)
const DISC_LANGS = ['de', 'en', 'fr', 'it', 'es', 'pt', 'nl', 'da', 'sv', 'no', 'fi', 'pl', 'cs', 'sk', 'hu', 'el', 'tr', 'ro', 'ja', 'ko', 'he', 'ar', 'id'];
// Name of a country in the UI language (e.g. 'de' -> 'Germany')
function regionName(c) { try { return new Intl.DisplayNames([LOC], { type: 'region' }).of(c.toUpperCase()) || c; } catch { return c; } }
// Sort orders of the Discover results ('released' = date of the newest episode, 'rank' = position in the chart / search result)
const DISC_SORTS = {
  rank: (a, b) => a.rank - b.rank,
  nameAsc: cmpName, nameDesc: (a, b) => cmpName(b, a),
  updDesc: (a, b) => b.released - a.released || a.rank - b.rank, updAsc: (a, b) => a.released - b.released || a.rank - b.rank,
  epsDesc: (a, b) => b.episodes - a.episodes || a.rank - b.rank,
};
const DISC_SORT_KEYS = [['rank', 'sort.rank'], ['nameAsc', 'sort.nameAsc'], ['nameDesc', 'sort.nameDesc'], ['updDesc', 'sort.updDesc'], ['updAsc', 'sort.updAsc'], ['epsDesc', 'sort.epsDesc']];

// The views (pages). VIEWS[name](route) builds one page in the main area.
/* ================= Views ================= */
// Page header with heading, optional extra text and an optional button on the right
function pageHead(title, sub, extra) {
  return h('div', { class: 'page-h' }, h('h1', null, title), sub ? h('span', { class: 'sub' }, sub) : null, h('span', { class: 'grow' }), extra);
}
// Asks before unsubscribing from a podcast (unless switched off with 'Do not ask again' or in the settings). Resolves to true = unsubscribe.
// The dialog lies on top of other windows (e.g. the info window) without closing them; Esc closes everything (then nothing happens).
function confirmUnsub(title) {
  if (SET.confirmUnsub === false) return Promise.resolve(true);
  return new Promise((resolve) => {
    const dontAsk = h('input', { type: 'checkbox' });
    let back;
    const done = async (ok) => {
      back.remove();
      if (ok && dontAsk.checked) await saveSetting({ confirmUnsub: false });
      resolve(ok);
    };
    back = h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target === back) done(false); } },
      h('div', { class: 'sheet confirm', role: 'alertdialog' },
        h('h2', null, t('unsub.title')),
        h('div', { class: 'ro' }, t('unsub.text', { t: title })),
        h('label', { class: 'set-check first' }, dontAsk, t('unsub.dontAsk')),
        h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: () => done(false) }, t('info.cancel')), h('button', { class: 'btn', onclick: () => done(true) }, t('unsub.go')))));
    overlay.append(back);
    back.querySelector('.btn:not(.sec)').focus();
  });
}
// Unsubscribes from a show after asking (see confirmUnsub), reloads the shows and reports it. Resolves to true if it was unsubscribed.
async function unsubscribe(id, title) {
  if (!(await confirmUnsub(title))) return false;
  await api.shows.unsubscribe(id); await loadShows(); updateBadges(); toast(t('sm.unsubDone', { t: title }));
  return true;
}
// Context menu of a show (right click in the overview): refresh feed, play/download latest episode, information, unsubscribe
function showMenu(s, x, y) {
  popup(x, y, [
    { label: t('sm.refresh'), icon: 'refresh', run: async () => { toast(t('show.refreshing')); try { await api.shows.refresh(s.id); toast(t('show.refreshed')); } catch (e) { toast(t('show.error', { e: errText(e) })); } } },
    '-',
    { label: t('sm.playLatest'), icon: 'play', run: async () => { const id = await api.shows.latestEp(s.id); if (id) playEpisode(id); else toast(t('sm.noEps')); } },
    { label: t('sm.dlLatest'), icon: 'download', run: async () => {
      const id = await api.shows.latestEp(s.id); if (!id) { toast(t('sm.noEps')); return; }
      const e = await api.eps.get(id);
      if (e && e.dl_state === 'done') { toast(t('sm.dlHave')); return; }
      api.dl.start(id); toast(t('sm.dlStarted')); } },
    '-',
    ...(s.subscribed !== 0 ? [{ label: t('aq.label'), icon: 'queue', run: () => autoQueuePicker(s, x, y) }, { label: t('grp.menu'), icon: 'shows', run: () => openGroupPicker(s) }] : []),
    { label: t('sm.info'), icon: 'info', run: () => openShowInfo(s.id) },
    { label: t('notes.exportShow'), icon: 'note', run: () => exportNotes('show', s.id) },
    { label: t('sm.unsub'), icon: 'trash', run: async () => { if (await unsubscribe(s.id, s.title) && state.route && state.route.name === 'shows') rerender(); } },
  ]);
}
// Date and time of a moment in the UI language, e.g. { d: '26.11.2026', t: '14:05' }
const fmtDayTime = (ms) => ({ d: new Intl.DateTimeFormat(LOC, { dateStyle: 'medium' }).format(new Date(ms)), t: new Intl.DateTimeFormat(LOC, { timeStyle: 'short' }).format(new Date(ms)) });
// Text of the warning sign of a show whose last update failed (with the time of the last successful update)
const failText = (s) => (s.last_refresh ? t('warn.failed', fmtDayTime(s.last_refresh)) : t('warn.failedNever'));
// Tile of a show: cover with counter of unplayed episodes, video badge and - if the last update failed - a warning sign at the top left
// (its tooltip names the last successful update); title, author; click opens it, right click the menu
function showTile(s) {
  const tile = h('div', { class: 'tile', onclick: () => go({ name: 'show', id: s.id }), oncontextmenu: (ev) => { ev.preventDefault(); showMenu(s, ev.clientX, ev.clientY); } },
    cover(s.image_url, ''), h('div', { class: 't' }, s.title), h('div', { class: 'a' }, s.author || ' '));
  const c = tile.firstChild;
  // (screen readers: the number of unplayed episodes in words at the end of the name, instead of the bare number in the badge)
  if (s.unplayed > 0) { c.append(h('span', { class: 'dot', 'aria-hidden': 'true' }, s.unplayed > 99 ? '99+' : s.unplayed)); tile.append(h('span', { class: 'sr-only' }, ', ' + t('a11y.unplayed', { n: s.unplayed }))); }
  if (s.is_video) c.append(h('span', { class: 'vid', html: icon('video', 12) }));
  if (s.fail_count > 0) c.append(h('span', { class: 'warn', title: failText(s), html: icon('warn', 28) }));
  return tile;
}
// Opens the show overview with only the given filter set (other filters and the search are cleared), e.g. { authors: ['Name'] }
function showsFilteredBy(preset) {
  state.filter = { ...newFilter(), ...preset }; saveFilter();
  go({ name: 'shows' });
}
// Line below the title of a show page: publisher and first category. Each is a link to the show overview filtered by it, as long as
// subscribed podcasts have that value (otherwise the filter would find nothing and be dropped).
function showByline(s) {
  const au = showAuthor(s), cat = showCats(s)[0];
  const part = (text, ok, tip, preset) => ok
    ? h('span', { class: 'lnk', title: tip, onclick: () => showsFilteredBy(preset) }, text)
    : h('span', null, text);
  const kids = [];
  if (au) kids.push(part(au, state.shows.some((x) => showAuthor(x) === au), t('show.byAuthor', { a: au }), { authors: [au] }));
  if (cat) { if (kids.length) kids.push(' · '); kids.push(part(cat, state.shows.some((x) => showCats(x).includes(cat)), t('show.byCat', { c: cat }), { cats: [cat] })); }
  return h('div', { class: 'au' }, kids);
}
// Notice shown when nothing is subscribed yet
const emptyLibrary = () => h('div', { class: 'empty' }, ic('shows', 44), h('h3', null, t('empty.lib')), t('empty.libSub'), SET.discoverOn === false ? null : h('div', { style: 'margin-top:16px' }, h('button', { class: 'btn', onclick: () => go({ name: 'discover' }) }, t('empty.discover'))));

/* ---- 'Recommendations' ---- */
// Heading, explanation and 'Show all' target of the sections of 'Recommendations' (keys as in home.rs)
const HOME_SECS = {
  continue: { title: () => t('v.continue') },
  queue: { title: () => t('nav.queue'), all: 'nowplaying' },
  series: { title: () => t('home.series'), sub: () => t('home.seriesSub') },
  favorites: { title: () => t('home.favs'), sub: () => t('home.favsSub') },
  category: { title: (s) => t('home.cat', { c: s.cat }) },
  // (the language name as the UI language writes it inside a sentence: 'allemand', 'German' - langName() would capitalise it)
  language: { title: (s) => t('home.lang', { l: (() => { try { return new Intl.DisplayNames([LOC], { type: 'language' }).of(s.lang) || s.lang; } catch { return s.lang; } })() }), sub: () => t('home.langSub') },
  short: { title: () => t('home.short'), sub: () => t('home.shortSub') },
  long: { title: () => t('home.long'), sub: () => t('home.longSub') },
  offline: { title: () => t('home.offline'), all: 'downloads' },
  forgotten: { title: () => t('home.forgotten'), sub: () => t('home.forgottenSub') },
  newSubs: { title: () => t('home.newSubs'), all: 'latest' },
  // from outside the subscriptions: 'Show all' opens the charts of the category in 'Discover' (if it is on)
  extCat: { title: (s) => t('home.extCat', { c: t('genre.' + s.genre) }), sub: () => t('home.extSub'), podcasts: true, allFn: (s) => { state.disc.genre = s.genre; saveDisc(); go({ name: 'discover' }); } },
  // podcasts recommended in the feeds of the subscriptions (podroll.rs) and, on a show page, by that show
  podroll: { title: () => t('podroll.homeTitle'), sub: () => t('podroll.homeSub'), podcasts: true },
  podrollShow: { title: (s) => t('podroll.title', { s: s.show }), podcasts: true },
  extTop: { title: () => t('home.extTop'), sub: () => t('home.extSub'), podcasts: true, allFn: () => { state.disc.genre = 0; saveDisc(); go({ name: 'discover' }); } },
};
// Card of a podcast that is not subscribed (recommendations from outside): click opens its page (preview), right click offers to
// subscribe or not to suggest it again
// A subscribed podcast (r.showId, possible in the podroll of a show page) opens its page directly and is marked 'Subscribed'; r.by = the
// subscribed shows that recommend it (podroll of the start page), shown as a tooltip and read out by screen readers.
function podCard(r) {
  const open = async () => {
    if (r.showId) { go({ name: 'show', id: r.showId }); return; }
    toast(t('disc.loadShow')); try { const id = await api.shows.preview(r.feedUrl); go({ name: 'show', id }); } catch (e) { toast(t('disc.feedErr', { e: errText(e) })); }
  };
  const by = r.by && r.by.length ? t('podroll.by', { s: r.by.join(', ') }) : '';
  const card = h('div', { class: 'card pod', title: by || null, oncontextmenu: (ev) => { ev.preventDefault(); popup(ev.clientX, ev.clientY, r.showId ? [
    { label: t('np.openShow'), icon: 'shows', run: open },
  ] : [
    { label: t('disc.sub'), icon: 'plus', run: async () => { const x = await api.shows.subscribe(r.feedUrl); await loadShows(); updateBadges(); toast(x && x.duplicate ? t('dupe.already', { t: x.title || r.title }) : t('disc.added', { t: r.title })); card.remove(); } },
    { label: t('disc.block'), icon: 'trash', run: async () => { await api.discover.block(r.feedUrl, r.title); card.remove(); } },
  ]); } },
  h('div', { class: 'cwrap', 'aria-label': r.title + (by ? ' – ' + by : ''), onclick: open }, cover(r.image)),
  h('div', { class: 't', title: r.title, onclick: open }, r.title),
  h('div', { class: 'a' }, r.showId ? [ic('check', 12), t('podroll.subscribed')] : r.author || ''));
  return card;
}
// Card of an episode: cover (click plays, a started episode shows its progress), title (click opens the details), podcast and length;
// right click opens the episode menu. key = the section of the card: in 'Continue listening' the menu also offers 'Don't show again' (the
// episode stays hidden there until it is heard again and again not finished, see home.rs)
function homeCard(e, key) {
  const extra = key === 'continue' ? [{ label: t('home.hideCont'), icon: 'hide', run: () => api.home.hideCont(e.id) }] : undefined;
  const started = e.position > 5 && e.duration && !e.played;
  const len = e.duration ? (started ? t('ep.left', { t: fmtMin(Math.max(0, e.duration - e.position)) }) : fmtMin(e.duration)) : '';
  return h('div', { class: 'card', 'data-ep': e.id, oncontextmenu: (ev) => { ev.preventDefault(); epMenu(e, ev.clientX, ev.clientY, extra); } },
    h('div', { class: 'cwrap', title: t('ep.play'), 'aria-label': t('a11y.playEp', { t: e.title }) + (len ? ' – ' + len : ''), onclick: () => playEpisode(e.id) }, cover(e.image_url || e.show_image), h('div', { class: 'pl', html: icon('play', 34) }),
      started ? h('div', { class: 'bar' }, h('i', { style: `width:${Math.min(100, (e.position / e.duration) * 100)}%` })) : null),
    h('div', { class: 't', title: e.title, onclick: () => openEpisode(e.id) }, e.title),
    h('div', { class: 'a' }, [e.show_title, len].filter(Boolean).join(' · ')));
}
// A section: heading (with explanation and 'Show all' if there is one), arrow buttons and the scrolling row of cards.
// The arrows scroll by the visible width; they are disabled at the start/end of the row and hidden if everything fits.
function homeRow(sec) {
  const def = HOME_SECS[sec.key] || { title: () => sec.key };
  const row = h('div', { class: 'hscroll' }, sec.items.map((x) => (def.podcasts ? podCard(x) : homeCard(x, sec.key))));
  const prev = h('button', { class: 'icon-btn', title: t('home.prev'), html: icon('chevron', 16), onclick: () => row.scrollBy({ left: -row.clientWidth * 0.9, behavior: scrollMode() }) });
  const next = h('button', { class: 'icon-btn flip', title: t('home.next'), html: icon('chevron', 16), onclick: () => row.scrollBy({ left: row.clientWidth * 0.9, behavior: scrollMode() }) });
  const arrows = h('div', { class: 'arrows' }, prev, next);
  const paint = () => {
    const max = row.scrollWidth - row.clientWidth;
    arrows.classList.toggle('hidden', max <= 2);
    prev.disabled = row.scrollLeft <= 2; next.disabled = row.scrollLeft >= max - 2;
  };
  row.addEventListener('scroll', paint, { passive: true });
  new ResizeObserver(paint).observe(row);
  return h('section', { class: 'home-sec' },
    h('div', { class: 'home-h' },
      h('div', null, h('h2', { class: 'sec' }, def.title(sec)), def.sub ? h('div', { class: 'home-sub' }, def.sub(sec)) : null),
      h('span', { class: 'grow' }),
      def.all ? h('button', { class: 'link-btn', onclick: () => go({ name: def.all }) }, t('home.all')) : null,
      def.allFn && viewOn('discover') ? h('button', { class: 'link-btn', onclick: () => def.allFn(sec) }, t('home.all')) : null, arrows),
    row);
}

// home = 'Recommendations' · shows = show overview · latest/saved/downloads/queue = episode lists · show = show page · discover = search/charts
const VIEWS = {
  // Start page: 'Continue listening' (started episodes) and new unplayed episodes
  // With a search text both parts only show the matching episodes.
  // The sections come from the core (see home.rs), each as a horizontally scrolling row of episode cards.
  // Podcasts from outside the subscriptions (setting recExternal, see external_recommendations in directory.rs) are loaded separately: they need
  // the internet and must not delay the own sections. They are placed after the first two own sections (without a search text).
  async home(route) {
    const { q, fields } = searchOf(route);
    const page = h('div', { class: 'page' }, pageHead(t('nav.home'), searchSub(q)));
    main.append(page);
    const ext = !q && SET.recExternal !== false ? api.home.external().catch(() => []) : Promise.resolve([]);
    // (recommendations from the podrolls of the subscriptions - setting 'podroll' - come first among the podcasts from outside)
    const roll = !q && SET.podroll !== false ? api.podroll.home().catch(() => []) : Promise.resolve([]);
    const extHost = h('div');
    const fillExt = async () => { for (const sec of [...await roll, ...await ext]) if (extHost.isConnected) extHost.append(homeRow(sec)); };
    if (!state.shows.length) {
      page.append(emptyLibrary(), extHost); fillExt();
      // (subscriptions that arrive later - from another view, an import or the synchronisation - rebuild the view)
      state.viewRefresh = (any) => (any('shows', 'feeds', 'sync') && state.shows.length ? go(route, { replace: true }) : null);
      return;
    }
    // running live broadcasts of the subscribed shows (not while searching)
    const live = q ? [] : await api.live.now().catch(() => []);
    if (live.length) page.append(h('h2', { class: 'sec' }, h('span', { class: 'live-dot', 'aria-hidden': 'true' }), t('live.nowTitle')),
      h('div', { class: 'live-list' }, live.map((l) => liveRow(l, { id: l.show_id, title: l.show_title, image_url: l.show_image }, true))));
    const sections = await api.home.sections({ q, fields });
    if (!sections.length) { page.append(q ? noHits(q) : h('div', { class: 'empty' }, t('v.uptodate')), extHost); fillExt(); return; }
    sections.forEach((sec, i) => { page.append(homeRow(sec)); if (i === Math.min(1, sections.length - 1)) page.append(extHost); });
    fillExt();
  },

  // Show overview with filter bar. draw() draws the grid according to the current filter, bar() builds the filter bar, changed() = save + update both.
  // With a search text only the subscribed shows whose name, episode titles or description match are shown (fields chosen by the user, see
  // the section 'Search'); the filter bar still applies.
  async shows(route) {
    const { q, fields } = searchOf(route);
    const hits = q ? new Set(await api.shows.search(q, fields)) : null;
    const sub = h('span', { class: 'sub' });
    const page = h('div', { class: 'page' }, h('div', { class: 'page-h' }, h('h1', null, t('nav.shows')), sub));
    main.append(page);
    if (!state.shows.length) {
      sub.textContent = t('shows.count', { n: 0 }); page.append(emptyLibrary());
      // (subscriptions that arrive later - from another view, an import or the synchronisation - rebuild the view)
      state.viewRefresh = (any) => (any('shows', 'feeds', 'sync') && state.shows.length ? go(route, { replace: true }) : null);
      return;
    }
    pruneFilter();
    const grpHost = h('div'), barHost = h('div', { class: 'fbar' }), gridHost = h('div');
    page.append(grpHost, barHost, gridHost);
    let vl = null;
    const draw = () => {
      if (vl) { vl.destroy(); state.lists = state.lists.filter((x) => x !== vl); vl = null; }
      gridHost.replaceChildren();
      const list = state.shows.filter((s) => showPasses(s) && (!hits || hits.has(s.id))).sort(SHOW_SORTS[showSort]);
      sub.textContent = (list.length === state.shows.length ? t('shows.count', { n: list.length }) : t('shows.shown', { n: list.length, total: state.shows.length })) + (q ? ' · ' + searchSub(q) : '');
      if (!list.length) {
        // No hit: offer to reset the filter if one is set (the search may have hits that the filter hides)
        gridHost.append(h('div', { class: 'empty' }, q ? t('search.none', { q }) : t('shows.noMatch'), filterActive() ? h('div', { style: 'margin-top:14px' }, h('button', { class: 'btn sec', onclick: () => { resetFilter(); bar(); draw(); } }, t('flt.reset'))) : null));
        return;
      }
      vl = new VList({ scroller: main, source: new ArraySource(list), grid: { minW: 160, text: 44, gap: 18 }, render: (s) => showTile(s) });
      state.lists.push(vl); vl.mount(gridHost);
    };
    const changed = () => { saveFilter(); bar(); draw(); };
    state.viewRefresh = (any) => { if (any('shows', 'feeds', 'sync', 'eps')) { const top = main.scrollTop; pruneFilter(); bar(); draw(); main.scrollTop = top; } };
    const bar = () => {
      barHost.replaceChildren();
      const f = state.filter;
      // the own groups (since 3.4.1): 'All' and one button per group (with its number of podcasts); 'Manage groups' at the end
      const gs = showGroups();
      const gBtn = (label, on, run) => h('button', { class: 'chip' + (on ? ' on' : ''), 'aria-pressed': String(on), onclick: run }, label);
      grpHost.replaceChildren(...(gs.length ? [h('div', { class: 'grp-row', role: 'group', 'aria-label': t('grp.title') },
        gBtn(t('grp.all'), !f.groups.length, () => { f.groups = []; changed(); }),
        ...gs.map(([g, n]) => gBtn(g + ' (' + n + ')', f.groups.length === 1 && f.groups[0] === g, () => { f.groups = [g]; changed(); })),
        h('button', { class: 'icon-btn', title: t('grp.manage'), 'aria-label': t('grp.manage'), html: icon('sliders', 16), onclick: openGroupManager }))] : []));
      const chip = (label, opts, selected) => filterChip(label, opts, selected, changed);
      const langs = filterLangs(), cats = filterCats(), authors = filterAuthors();
      if (langs.length > 1) barHost.append(chip(t('flt.lang'), langs, f.langs));
      if (cats.length > 1) barHost.append(chip(t('flt.cat'), cats, f.cats));
      if (authors.length > 1) barHost.append(chip(t('flt.author'), authors, f.authors));
      barHost.append(pillSelect(t('flt.upd'), ['any', '24h', '7d', '1m', '2m', '6m', '1y', 'old'].map((k) => [k, t('flt.' + k)]), f.upd, (v) => { f.upd = v; changed(); }));
      barHost.append(h('label', { class: 'fsel chk' }, h('input', { type: 'checkbox', ...(f.unplayed ? { checked: '' } : {}), onchange: (ev) => { f.unplayed = ev.target.checked; changed(); } }), t('flt.unplayed')));
      if (filterActive()) barHost.append(h('button', { class: 'link', onclick: () => { resetFilter(); changed(); } }, t('flt.reset')));
      // the sort order comes last: it is placed at the right edge, away from the filter options
      barHost.append(sortSelect([['nameAsc', 'sort.nameAsc'], ['nameDesc', 'sort.nameDesc'], ['updAsc', 'sort.updAsc'], ['updDesc', 'sort.updDesc']], showSort,
        (v) => { showSort = v; try { localStorage.setItem('showSort', v); } catch {} draw(); }));
    };
    bar(); draw();
  },

  // Latest episodes of all subscriptions, limited to the period chosen in the settings (the core adds it, see with_since in commands.rs);
  // the header names the period. Like all episode lists: with a search text only the matching episodes of the view, see searchOf.
  async latest(route) {
    const { q, fields } = searchOf(route);
    donate('latest');
    const range = t('set.lat.' + (SET.latestRange || '7d'));
    main.append(h('div', { class: 'page' }, pageHead(t('nav.latest'), [range, searchSub(q)].filter(Boolean).join(' · ')),
      episodeList({ kind: 'latest', q, fields }, { empty: q ? noHits(q) : h('div', { class: 'empty' }, h('h3', null, t('latest.none')), t('latest.noneSub')) })));
  },
  // 'History': the episodes heard, most recently heard first - also the ones heard on other devices (the synchronisation passes on the
  // playback positions). An episode can be removed from the history (menu); 'Clear history' hides everything heard until now. Both only
  // affect this view: the episodes stay played / keep their position.
  async history(route) {
    const { q, fields } = searchOf(route);
    const clear = h('button', { class: 'btn sec sm', onclick: async () => {
      if (!(await askConfirm(t('hist.clearTitle'), t('hist.clearText'), t('hist.clear')))) return;
      SET = { ...SET, ...(await api.history.clear()) }; toast(t('hist.cleared'));
    } }, ic('trash', 14), t('hist.clear'));
    main.append(h('div', { class: 'page' }, pageHead(t('nav.history'), searchSub(q), clear),
      episodeList({ kind: 'history', q, fields }, { heard: true, menu: (e) => [{ label: t('hist.remove'), icon: 'trash', run: () => api.history.remove(e.id) }],
        empty: q ? noHits(q) : h('div', { class: 'empty' }, ic('history', 40), h('h3', null, t('hist.none')), t('hist.noneSub')) })));
  },
  // Review of the year (see reviewView)
  async review() { await reviewView(); },
  // Transcript search: the search field searches the transcripts of all episodes in the search index (see trindex.rs); every hit shows
  // the place with its time - a click plays from there. Without a search text the view explains itself and shows the state of the index.
  async transcripts(route) {
    const q = ((route && route.q) || '').trim();
    const st = await api.eps.trIndex().catch(() => ({ indexed: 0, pending: 0 }));
    const status = h('div', { class: 'set-hint' }, t('trs.status', { n: st.indexed }) + (st.pending && SET.trIndex !== false ? ' ' + t('trs.pending', { n: st.pending }) : '') + (SET.trIndex === false ? ' ' + t('trs.off') : ''));
    const body = q
      ? episodeList({ kind: 'transcripts', q }, { empty: h('div', { class: 'empty' }, ic('search', 40), h('h3', null, t('search.none', { q })), t('trs.noneSub')) })
      : h('div', { class: 'empty' }, ic('transcript', 40), h('h3', null, t('trs.title')), t('trs.intro'));
    main.append(h('div', { class: 'page' }, pageHead(t('nav.transcripts'), searchSub(q)), status, body));
  },
  // 'Bookmarks': all marked places, newest first (with the search text of the view: only those whose note, episode or podcast matches),
  // see bookmarkRow and the section 'Bookmarks'
  async bookmarks(route) {
    const q = ((route && route.q) || '').trim();
    const list = h('div', { class: 'bm-list' });
    // (since 3.5.4: all notes and bookmarks as a Markdown file, see exportNotes)
    const exp = h('button', { class: 'btn sec sm', onclick: () => exportNotes('all', 0) }, ic('note', 14), t('notes.export'));
    main.append(h('div', { class: 'page' }, pageHead(t('nav.bookmarks'), searchSub(q), exp), list));
    const draw = async () => {
      const items = await api.bookmarks.list(q);
      if (!list.isConnected) return;
      list.replaceChildren(...(items.length ? items.map((b) => bookmarkRow(b, true))
        : [q ? noHits(q) : h('div', { class: 'empty' }, ic('flag', 40), h('h3', null, t('bm.none')), t('bm.noneSub'))]));
    };
    await draw();
    state.viewRefresh = (any) => (any('bookmarks', 'sync', 'shows') ? draw() : null);
  },
  // Saved episodes
  async saved(route) {
    const { q, fields } = searchOf(route);
    main.append(h('div', { class: 'page' }, pageHead(t('nav.saved'), searchSub(q)), q ? null : remindersSection(), episodeList({ kind: 'saved', q, fields }, { empty: q ? noHits(q) : h('div', { class: 'empty' }, ic('bookmark', 40), h('h3', null, t('saved.none')), t('saved.sub')) })));
  },
  // Favorites (since 3.4.0): the rated episodes, best first (among the same rating the most recently rated first). Filters: podcast (only
  // the ones with rated episodes) and minimum rating, remembered in the browser storage.
  async favorites(route) {
    const { q, fields } = searchOf(route);
    let f = { show: 0, min: 1 };
    try { f = { ...f, ...JSON.parse(localStorage.getItem('favFilter') || '{}') }; } catch { /* default */ }
    const shows = await api.eps.ratedShows();
    if (f.show && !shows.some((s) => s.id === f.show)) f.show = 0;
    const store = () => { try { localStorage.setItem('favFilter', JSON.stringify(f)); } catch { /* not stored */ } rerender(); };
    const pick = (label, value, opts, on) => {
      const s = h('select', { class: 'sel' }, opts.map(([v, l]) => h('option', { value: String(v), ...(String(v) === String(value) ? { selected: '' } : {}) }, l)));
      s.onchange = () => on(s.value);
      return h('label', { class: 'fav-f' }, h('span', null, label), s);
    };
    const bar = shows.length ? h('div', { class: 'fav-bar' },
      pick(t('flt.show'), f.show, [[0, t('fav.allShows')], ...shows.map((s) => [s.id, s.title])], (v) => { f.show = +v; store(); }),
      pick(t('rate.label'), f.min, [1, 2, 3, 4, 5].map((n) => [n, t('fav.atLeast', { n })]), (v) => { f.min = +v; store(); })) : null;
    const filtered = f.show || f.min > 1;
    main.append(h('div', { class: 'page' }, pageHead(t('nav.favorites'), searchSub(q)), bar,
      episodeList({ kind: 'rated', minRating: f.min, ...(f.show ? { showIds: [f.show] } : {}), q, fields }, {
        empty: q ? noHits(q) : filtered ? h('div', { class: 'empty' }, t('fav.noMatch')) : h('div', { class: 'empty' }, ic('star', 40), h('h3', null, t('fav.none')), t('fav.sub')) })));
  },
  // Downloads: running and waiting downloads first (with the progress ring), then the downloaded episodes; with count and storage usage
  // and a filter bar (podcast, language, category, played state), all in the same style. The bar offers only podcasts/languages/categories
  // that occur among the downloads; a podcast, language or category chip is hidden if there is just one value, and the played state chip
  // appears only if played and unplayed downloads exist at the same time.
  async downloads(route) {
    const { q, fields } = searchOf(route);
    const [u, dlShows, pc] = await Promise.all([api.dl.usage(), api.dl.shows(), api.dl.playedCounts()]);
    const f = state.dlFilter;
    const langs = [...new Set(dlShows.map((s) => s.language).filter(Boolean))].map((c) => [c, langName(c)]).sort((a, b) => a[1].localeCompare(b[1], LOC));
    const cats = [...new Set(dlShows.flatMap(showCats))].map((c) => [c, c]).sort((a, b) => a[1].localeCompare(b[1], LOC));
    const pods = dlShows.map((s) => [s.id, s.title]);
    // The played filter makes sense only if there are played and unplayed episodes at the same time
    const hasBoth = pc.played > 0 && pc.unplayed > 0;
    if (!Array.isArray(f.played)) f.played = []; // (an older stored filter had a text here)
    keepOnly(f.played, (x) => hasBoth && (x === 'played' || x === 'unplayed'));
    // Drop selections that no longer exist (e.g. all downloads of a podcast were deleted)
    keepOnly(f.shows, (x) => pods.length > 1 && pods.some((p) => p[0] === x));
    keepOnly(f.langs, (x) => langs.length > 1 && langs.some((l) => l[0] === x));
    keepOnly(f.cats, (x) => cats.length > 1 && cats.some((c) => c[0] === x));
    const barHost = h('div', { class: 'fbar' }), listHost = h('div');
    const reset = () => { for (const a of [f.shows, f.langs, f.cats, f.played]) a.length = 0; changed(); };
    const draw = () => {
      disposeView();
      const none = dlFilterActive()
        ? h('div', { class: 'empty' }, q ? t('search.none', { q }) : t('dl.noMatch'), h('div', { style: 'margin-top:14px' }, h('button', { class: 'btn sec', onclick: reset }, t('flt.reset'))))
        : q ? noHits(q) : h('div', { class: 'empty' }, ic('download', 40), h('h3', null, t('dl.none')), t('dl.noneSub'));
      listHost.replaceChildren(episodeList({ kind: 'downloads', showIds: f.shows, langs: f.langs, cats: f.cats, played: f.played, sort: dlSort, q, fields }, { empty: none }));
    };
    const bar = () => {
      barHost.replaceChildren();
      if (pods.length > 1) barHost.append(filterChip(t('flt.show'), pods, f.shows, changed));
      if (langs.length > 1) barHost.append(filterChip(t('flt.lang'), langs, f.langs, changed));
      if (cats.length > 1) barHost.append(filterChip(t('flt.cat'), cats, f.cats, changed));
      if (hasBoth) barHost.append(filterChip(t('dl.state'), [['played', t('dl.stPlayed')], ['unplayed', t('dl.stUnplayed')]], f.played, changed));
      if (dlFilterActive()) barHost.append(h('button', { class: 'link', onclick: reset }, t('flt.reset')));
      barHost.append(sortSelect(DL_SORT_KEYS, dlSort, (v) => { dlSort = v; try { localStorage.setItem('dlSort', v); } catch {} draw(); }));
    };
    function changed() { saveDlFilter(); bar(); draw(); }
    // after changes: the number and size in the header (the list updates itself)
    state.viewRefresh = async (any) => {
      if (!any('dl', 'eps', 'sync', 'feeds', 'shows')) return;
      const u2 = await api.dl.usage(), sub = main.querySelector('.page-h .sub');
      if (sub) sub.textContent = [u2.n ? t('info.epsCount', { n: u2.n }) + ' · ' + fmtBytes(u2.bytes) : '', searchSub(q)].filter(Boolean).join(' · ');
    };
    main.append(h('div', { class: 'page' },
      pageHead(t('nav.downloads'), [u.n ? t('info.epsCount', { n: u.n }) + ' · ' + fmtBytes(u.bytes) : '', searchSub(q)].filter(Boolean).join(' · '), h('button', { class: 'btn sec', onclick: () => api.dl.openFolder() }, t('dl.folder'))),
      barHost, listHost));
    bar(); draw();
  },
  // 'Now playing': the episode that is playing (cover, date and length, title, podcast, play button, add to playlist, people, description, chapters and
  // transcript) and below it 'Up next' - the queue, either the playlist it was started from (named) or episodes the user chose; it can be
  // saved as a playlist, cleared and its entries moved or removed. The search field searches 'Up next'. Without an episode only 'Up next'.
  async nowplaying(route) {
    donate('queue');
    const { q, fields } = searchOf(route);
    const page = h('div', { class: 'page' }, pageHead(t('nav.nowplaying'), searchSub(q)));
    main.append(page);
    const e = state.ep ? await api.eps.get(state.ep.id) : null;
    if (state.ep && state.ep.live) page.append(liveNowPlaying(state.ep));
    else if (!e) page.append(h('div', { class: 'empty np-none' }, ic('nowplaying', 40), h('h3', null, t('np.nothing')), t('np.nothingSub')));
    else {
      const x = await loadExtras(e.id);
      const playBtn = h('button', { class: 'btn', onclick: () => togglePlay() });
      const paintPlay = () => playBtn.replaceChildren(ic(media.paused ? 'play' : 'pause', 16), t(media.paused ? 'ep.play' : 'ep.pause'));
      // (follows play/pause while the view is on screen; afterwards the listeners remove themselves)
      const onMedia = () => { if (!playBtn.isConnected) { media.removeEventListener('play', onMedia); media.removeEventListener('pause', onMedia); return; } paintPlay(); };
      paintPlay();
      media.addEventListener('play', onMedia); media.addEventListener('pause', onMedia);
      const desc = h('div', { class: 'desc rich np-desc' }, sanitize(e.description));
      const more = h('button', { class: 'more', onclick: () => { desc.classList.toggle('open'); more.textContent = desc.classList.contains('open') ? t('show.less') : t('show.more'); } }, t('show.more'));
      page.append(h('div', { class: 'show-head np-head' }, cover(e.image_url || e.show_image),
        h('div', { style: 'flex:1;min-width:0' },
          h('div', { class: 'np-meta' }, [fmtDate(e.pub_date), e.duration ? fmtMin(e.duration) : '', e.is_video ? t('d.video') : ''].filter(Boolean).join(' · ')),
          h('h1', { class: 'np-h1' }, e.title),
          h('div', { class: 'au' }, h('span', { class: 'lnk', onclick: () => go({ name: 'show', id: e.show_id }) }, e.show_title)),
          starWidget(e),
          h('div', { class: 'btns' }, playBtn,
            h('button', { class: 'btn sec', onclick: (ev) => { const r = ev.currentTarget.getBoundingClientRect(); playlistPicker(e, r.left, r.bottom + 4, true); } }, ic('playlist', 16), t('d.toPlaylist')),
            // own clip of the episode (since 3.5.2)
            h('button', { class: 'btn sec np-clip', onclick: () => openClip(e) }, ic('scissors', 16), t('clip.short'))),
          x && x.people.length ? peopleRow(x.people) : null)),
        noteBox(e),
        ...(e.description ? [desc, more] : []));
      // chapters and transcript (loaded when needed, see extras.rs)
      if (x && (x.chapters || x.maybeChapters)) {
        const host = h('div');
        page.append(host);
        loadChapters(e.id).then((chs) => { if (chs.length && host.isConnected) { host.append(h('h2', { class: 'sec' }, t('p.chapters')), h('div', { class: 'np-box' }, chapterList(chs, e.id))); markChapters(); } });
      }
      // soundbites of the feed (since 3.5.0)
      if (x && x.soundbites && x.soundbites.length) page.append(h('div', null, h('h2', { class: 'sec' }, t('sb.title')), h('div', { class: 'np-box' }, soundbiteList(x.soundbites, e.id))));
      // comments (since 3.5.1)
      if (x && x.social) page.append(h('div', null, h('h2', { class: 'sec' }, t('cm.title')), h('div', { class: 'np-box' }, commentsBox(e.id, x.social))));
      if (x && x.transcript) {
        const host = h('div', null, h('h2', { class: 'sec' }, t('p.transcript')), h('div', { class: 'np-box np-tr' }, h('div', { class: 'empty sm' }, t('ch.loading'))));
        page.append(host);
        loadTranscript(e.id).then((tr) => { if (!host.isConnected) return; host.lastChild.replaceChildren(tr && tr.segments.length ? transcriptView(tr, e.id) : h('div', { class: 'empty sm' }, t('tr.error'))); });
      } else if (x && !MOBILE && (trLocal.status || (await loadTrStatus())) && trSupported()) {
        page.append(h('div', null, h('h2', { class: 'sec' }, t('p.transcript')), h('div', { class: 'np-box np-trmake' }, h('p', { class: 'set-hint' }, t('ltr.npHint')), trButton(e))));
      }
    }
    // 'Up next'
    const upHost = h('div', { class: 'np-up' }), upHead = h('div');
    page.append(upHost);
    // head of 'Up next' (source playlist, save, clear) - drawn again after changes; the list below updates itself
    const drawHead = async () => {
      const [src, ids] = await Promise.all([api.queue.source(), api.queue.ids()]);
      const saveBtn = !src && ids.length ? h('button', { class: 'btn sec sm', onclick: async () => {
        const name = await askName(t('np.saveAsTitle'), t('pl.defaultName'), t('pl.save')); if (!name) return;
        await api.queue.saveAs(name); toast(t('pl.saved', { n: name }));
      } }, ic('playlist', 14), t('np.saveAs')) : null;
      upHead.replaceChildren(
        h('div', { class: 'page-h', style: 'margin-top:26px' }, h('h2', { class: 'sec', style: 'margin:0' }, t('nav.queue')),
          src ? h('span', { class: 'sub' }, t('np.fromPlaylist'), ' ', h('span', { class: 'lnk', onclick: () => go({ name: 'playlist', id: src.id }) }, '„' + src.name + '“')) : null,
          h('span', { class: 'grow' }),
          h('button', { class: 'btn sec sm q-plan', onclick: openPlanner }, ic('clock', 14), t('plan.button')), saveBtn,
          ids.length ? h('button', { class: 'btn sec sm', onclick: () => api.queue.clear() }, t('q.clear')) : null),
        endsAt);
      paintEnd();
    };
    // 'ends at' (since 3.5.2): when 'Up next' (and the rest of the episode playing) will be heard at the current speed; again every 30
    // seconds and when the speed changes
    const endsAt = h('div', { class: 'q-end', 'aria-live': 'off' });
    const paintEnd = async () => {
      const playing = state.ep && !state.ep.live ? state.ep.id : 0;
      const r = await api.queue.remaining(playing).catch(() => null);
      if (!r) return;
      const cur = playing ? Math.max(0, (isFinite(media.duration) && media.duration > 0 ? media.duration : (state.ep.duration || 0)) - media.currentTime) : 0;
      const secs = (cur + r.secs) / (media.playbackRate || 1);
      endsAt.textContent = secs >= 60 ? endsAtText(secs, r.unknown) : '';
    };
    const endTimer = setInterval(() => { if (!endsAt.isConnected) { clearInterval(endTimer); media.removeEventListener('ratechange', onRate); return; } paintEnd(); }, 30000);
    const onRate = () => paintEnd();
    media.addEventListener('ratechange', onRate);
    upHost.append(upHead,
        episodeList({ kind: 'queue', q, fields }, { empty: q ? noHits(q) : h('div', { class: 'empty sm' }, t('np.upEmpty')),
          // (moving by drag and drop only without a search text - the positions of a filtered list are not the ones of the queue)
          reorder: q ? null : { key: 'queue', move: (id, to) => api.queue.move(id, to) },
          menu: (ep) => [
            { label: t('m.up'), icon: 'chevron', run: () => api.queue.move(ep.id, 'up') },
            { label: t('m.down'), icon: 'chevron', run: () => api.queue.move(ep.id, 'down') },
            { label: t('m.top'), icon: 'chevron', run: () => api.queue.move(ep.id, 'top') },
          ] }));
    state.viewRefresh = (any) => (any('queue', 'playlists', 'sync') ? drawHead() : null);
    await drawHead();
  },

  // Playlists: all playlists as tiles (picture of the first covers, name, number of episodes and length); click opens one, right click:
  // play, rename, delete. 'New playlist' at the top. The search field searches the names.
  async playlists(route) {
    const { q } = searchOf(route);
    let list = await api.playlists.list();
    if (q) list = list.filter((p) => p.name.toLocaleLowerCase(LOC).includes(q.toLocaleLowerCase(LOC)));
    const page = h('div', { class: 'page' }, pageHead(t('nav.playlists'), [list.length ? t('pl.countN', { n: list.length }) : '', searchSub(q)].filter(Boolean).join(' · '),
      h('div', { class: 'btns' },
        h('button', { class: 'btn sec', onclick: importPlaylist }, ic('download', 16), t('plShare.import')),
        h('button', { class: 'btn sec', onclick: () => openSmartEditor(null) }, ic('sliders', 16), t('smart.new')),
        h('button', { class: 'btn sec', onclick: async () => { const name = await askName(t('pl.newTitle'), t('pl.defaultName'), t('pl.create')); if (name) { const id = await api.playlists.create(name, []); toast(t('pl.created', { n: name })); go({ name: 'playlist', id }); } } }, ic('plus', 16), t('pl.new')))));
    main.append(page);
    const body = h('div');
    page.append(body);
    const fill = (list) => {
      if (!list.length) { body.replaceChildren(q ? noHits(q) : h('div', { class: 'empty' }, ic('playlist', 44), h('h3', null, t('pl.none')), t('pl.noneSub'))); return; }
      body.replaceChildren(h('div', { class: 'pl-grid' }, list.map((p) => h('div', { class: 'tile', onclick: () => go({ name: 'playlist', id: p.id }), oncontextmenu: (ev) => { ev.preventDefault(); playlistMenu(p, ev.clientX, ev.clientY); } },
        playlistCover(p), h('div', { class: 't' }, p.name), h('div', { class: 'a' }, playlistInfo(p))))));
    };
    fill(list);
    // after changes: the tiles anew, in place (the view keeps its scroll position)
    state.viewRefresh = async (any) => {
      if (!any('playlists', 'sync', 'feeds', 'eps')) return;
      let l2 = await api.playlists.list();
      if (q) l2 = l2.filter((p) => p.name.toLocaleLowerCase(LOC).includes(q.toLocaleLowerCase(LOC)));
      const top = main.scrollTop; fill(l2); main.scrollTop = top;
      const sub = page.querySelector('.page-h .sub'); if (sub) sub.textContent = [l2.length ? t('pl.countN', { n: l2.length }) : '', searchSub(q)].filter(Boolean).join(' · ');
    };
  },
  // One playlist: picture, name, number and length, 'Play', 'Rename', 'Delete', and its episodes (move up/down, remove in their menu)
  async playlist(route) {
    const { q, fields } = searchOf(route);
    let p = await api.playlists.get(route.id);
    if (!p) return VIEWS.playlists({ name: 'playlists' });
    const coverHost = h('div', { class: 'pl-cover-host' }, playlistCover(p)), title = h('h1', null, p.name), info = h('div', { class: 'au' }, playlistInfo(p));
    const playBtn = h('button', { class: 'btn', ...(p.n ? {} : { disabled: '' }), onclick: () => playPlaylist(p) }, ic('play', 16), t('pl.play'));
    const epsHead = h('h2', { class: 'sec', style: 'margin:0' }, t('show.eps', { n: p.n }));
    // after changes: picture, name, number and length in place (the list of episodes updates itself)
    state.viewRefresh = async (any) => {
      if (!any('playlists', 'sync', 'feeds', 'eps')) return;
      const p2 = await api.playlists.get(p.id);
      if (!p2) { go({ name: 'playlists' }, { replace: true }); return; }
      if (JSON.stringify([p2.covers, p2.more]) !== JSON.stringify([p.covers, p.more])) coverHost.replaceChildren(playlistCover(p2));
      p = p2; title.textContent = p.name; info.textContent = playlistInfo(p); epsHead.textContent = t('show.eps', { n: p.n }); playBtn.disabled = !p.n;
    };
    const page = h('div', { class: 'page' },
      state.history.length ? h('button', { class: 'back', onclick: back }, ic('chevron', 16), t('show.back')) : null,
      h('div', { class: 'show-head pl-head' }, coverHost,
        h('div', { style: 'flex:1;min-width:0' }, title, info,
          h('div', { class: 'btns' }, playBtn,
            p.rules ? h('button', { class: 'btn sec', onclick: () => openSmartEditor(p) }, ic('sliders', 16), t('smart.edit')) : null,
            h('button', { class: 'btn sec', onclick: () => renamePlaylist(p) }, t('pl.rename')),
            h('button', { class: 'btn sec', onclick: () => sharePlaylist(p) }, ic('share', 16), t('plShare.menu')),
            h('button', { class: 'btn sec', onclick: () => deletePlaylist(p, true) }, ic('trash', 16), t('pl.delete'))))),
      h('div', { class: 'page-h', style: 'margin-top:8px' }, epsHead, q ? h('span', { class: 'sub' }, searchSub(q)) : null),
      episodeList({ kind: 'playlist', playlistId: p.id, q, fields }, { empty: q ? noHits(q) : h('div', { class: 'empty sm' }, t(p.rules ? 'smart.empty' : 'pl.empty')),
        // starting an episode here: the following episodes of the playlist become 'Up next'
        play: (ep) => playFromPlaylist(p.id, ep.id),
        // (a smart playlist has the order of its rules: no moving or removing by hand)
        reorder: q || p.rules ? null : { key: 'pl' + p.id, move: (id, to) => api.playlists.move(p.id, id, to) },
        menu: (ep) => p.rules ? [] : [
          { label: t('m.up'), icon: 'chevron', run: () => api.playlists.move(p.id, ep.id, 'up') },
          { label: t('m.down'), icon: 'chevron', run: () => api.playlists.move(p.id, ep.id, 'down') },
          { label: t('m.top'), icon: 'chevron', run: () => api.playlists.move(p.id, ep.id, 'top') },
          { label: t('m.removePl'), icon: 'trash', run: () => api.playlists.remove(p.id, ep.id) },
        ] }));
    main.append(page);
  },

  // Show page: header with cover, description and actions (subscribe, refresh, auto-download, mark all as played) and the episode list.
  // The search field searches the episodes of this show.
  async show(route) {
    const { q, fields } = searchOf(route);
    const s = await api.shows.get(route.id);
    if (!s) return VIEWS.shows();
    const subscribed = !!s.subscribed;
    const desc = h('div', { class: 'desc' }, sanitize(s.description));
    const more = h('button', { class: 'more', onclick: () => { desc.classList.toggle('open'); more.textContent = desc.classList.contains('open') ? t('show.less') : t('show.more'); } }, t('show.more'));
    const listHost = h('div');
    // Seasons (only if the feed numbers its episodes by seasons, at least two): a row of chips 'All seasons', 'Season 1' (or the name
    // the feed gives the season) ... above the list; a season lists its episodes from the first one on. The choice is part of the route.
    const season = Number.isInteger(route.season) ? route.season : null;
    const draw = () => { disposeView(); listHost.replaceChildren(episodeList({ kind: 'show', showId: s.id, q, fields, ...(season !== null ? { season } : {}) }, { showName: false, empty: q ? noHits(q) : undefined })); };
    const seasonHost = h('div');
    const trailerHost = h('div');
    // live broadcasts of the show (running, announced, recently ended) above the trailer
    // (drawn again after updates of the feeds - a broadcast may have started or ended)
    const liveHost = h('div');
    const drawLive = () => api.live.show(s.id).then((list) => {
      if (liveHost.isConnected) liveHost.replaceChildren(...(list.length ? [h('h2', { class: 'sec' }, t('live.title')), h('div', { class: 'live-list' }, list.map((l) => liveRow(l, s)))] : []));
    });
    drawLive();
    // podcasts recommended by the show (podroll; setting 'podroll') below the trailer, as a row of cards
    const rollHost = h('div');
    if (SET.podroll !== false) api.podroll.show(s.id).then((items) => { if (items.length && rollHost.isConnected) rollHost.append(homeRow({ key: 'podrollShow', show: s.title, items })); }).catch(() => {});
    state.viewRefresh = (any) => (any('feeds', 'sync') ? drawLive() : null);
    api.shows.seasons(s.id).then(({ seasons, trailer }) => {
      if (!seasonHost.isConnected) return;
      if (seasons.length >= 2) {
        const pick = (n) => go({ ...route, season: n === null ? undefined : n }, { replace: true });
        seasonHost.append(h('div', { class: 'season-bar' },
          h('button', { class: 'chip' + (season === null ? ' on' : ''), onclick: () => pick(null) }, t('show.allSeasons')),
          seasons.map((x) => h('button', { class: 'chip' + (season === x.season ? ' on' : ''), title: t('show.seasonEps', { n: x.n }), onclick: () => pick(x.season) },
            x.name || t('show.season', { n: x.season })))));
      }
      // Trailer: the newest trailer of the show as its own row above the episodes (not while searching or inside a season)
      if (trailer && !q && season === null) trailerHost.append(h('h2', { class: 'sec' }, t('show.trailer')), h('div', { class: 'list' }, episodeRow(trailer, 0, { showName: false })));
    });
    // (a local podcast - a folder on this computer, see local.rs: 'Remove' instead of 'Subscribed', 'Read folder again', 'Open folder')
    const local = isLocalUrl(s.feed_url);
    const subBtn = h('button', { class: 'btn' + (subscribed ? ' sec' : '') }, subscribed ? t(local ? 'local.remove' : 'show.subscribed') : t(local ? 'local.readd' : 'show.subscribe'));
    subBtn.onclick = async () => {
      if (subscribed) { if (await unsubscribe(s.id, s.title)) go({ name: 'show', id: s.id }, { replace: true }); return; }
      else {
        const r = await api.shows.subscribeId(s.id);
        if (r && r.duplicate) { toast(t('dupe.already', { t: r.title || s.title })); await loadShows(); updateBadges(); go({ name: 'show', id: r.showId }, { replace: true }); return; }
      }
      await loadShows(); updateBadges(); go({ name: 'show', id: s.id }, { replace: true });
    };
    // the people of the show (hosts, ...) below the header, as soon as loaded
    const peopleHost = h('div');
    api.people.show(s.id).then((list) => { if (list.length) peopleHost.append(peopleRow(list)); });
    const auto = h('label', { class: 'toggle' }, h('input', { type: 'checkbox', ...(s.auto_download ? { checked: '' } : {}), onchange: (ev) => { api.shows.setAuto(s.id, ev.target.checked); toast(ev.target.checked ? t('show.autoOn') : t('show.autoOff')); } }), t('show.auto'));
    const page = h('div', { class: 'page' },
      state.history.length ? h('button', { class: 'back', onclick: back }, ic('chevron', 16), t('show.back')) : null,
      h('div', { class: 'show-head' }, cover(s.image_url),
        h('div', { style: 'flex:1;min-width:0' }, h('h1', null, s.title), showByline(s),
          local ? h('div', { class: 'local-path', title: s.feed_url.slice(6) }, ic('folder', 14), h('span', null, t('local.badge') + ' · ' + s.feed_url.slice(6))) : null, desc, more,
          h('div', { class: 'btns' }, subBtn,
            h('button', { class: 'btn sec', onclick: async () => { toast(t('show.refreshing')); try { await api.shows.refresh(s.id); toast(t('show.refreshed')); } catch (e) { toast(t('show.error', { e: errText(e) })); } } }, ic('refresh', 16), t(local ? 'local.rescan' : 'show.refresh')),
            local ? h('button', { class: 'btn sec', onclick: () => api.local.open(s.id) }, ic('folder', 16), t('local.open')) : null,
            subscribed && !local ? auto : null,
            subscribed ? h('button', { class: 'btn sec', onclick: async () => { await api.shows.markAllPlayed(s.id); } }, t('show.markAll')) : null))),
      peopleHost, fundingRow(s), metaRow(s), rhythmRow(s), liveHost, trailerHost, rollHost,
      h('div', { class: 'page-h', style: 'margin-top:8px' }, h('h2', { class: 'sec', style: 'margin:0' }, t('show.eps', { n: s.ep_count })), q ? h('span', { class: 'sub' }, searchSub(q)) : null),
      seasonHost, listHost);
    main.append(page);
    draw();
  },

  // Person (Podcasting 2.0 <podcast:person>, see 'Chapters, transcript, people'): picture, name, roles and website, the podcasts with them
  // (hosts of the whole show are marked) and the episodes in which they appear. The search field searches these episodes.
  async person(route) {
    const { q, fields } = searchOf(route);
    const p = await api.people.get(route.key);
    const page = h('div', { class: 'page' }, state.history.length ? h('button', { class: 'back', onclick: back }, ic('chevron', 16), t('show.back')) : null);
    main.append(page);
    if (!p) { page.append(h('div', { class: 'empty' }, t('person.none'))); return; }
    page.append(h('div', { class: 'person-head' },
      h('div', { class: 'av big' }, p.img ? coverImg(p.img) : initials(p.name)),
      h('div', null, h('h1', null, p.name), h('div', { class: 'sub' }, p.roles.map(roleName).join(' · ')),
        p.href ? h('button', { class: 'btn sec sm', style: 'margin-top:10px', onclick: () => api.openExternal(p.href) }, ic('link', 14), t('person.web')) : null)));
    page.append(h('h2', { class: 'sec' }, t('person.shows')),
      h('div', { class: 'person-shows' }, p.shows.map((s) => h('div', { class: 'tile', onclick: () => go({ name: 'show', id: s.id }) },
        cover(s.image_url, ''), h('div', { class: 't' }, s.title), h('div', { class: 'a' }, s.host ? t('person.hostOf') : s.author || ' ')))));
    if (p.episodes) {
      page.append(h('div', { class: 'page-h', style: 'margin-top:22px' }, h('h2', { class: 'sec', style: 'margin:0' }, t('person.eps', { n: p.episodes })), q ? h('span', { class: 'sub' }, searchSub(q)) : null),
        episodeList({ kind: 'person', person: p.key, q, fields }, { empty: q ? noHits(q) : undefined }));
    }
    // Appearances in other podcasts (since 3.5.5; Podcast Index searches all podcasts it knows for the name). Only on a click: the name
    // then goes to Podcast Index. A hit opens its podcast (as a preview if it is not subscribed).
    if (SET.piAvailable && !q) {
      const host = h('div', { class: 'elsewhere' });
      const btn = h('button', { class: 'btn sec sm', onclick: async () => {
        btn.disabled = true; host.replaceChildren(h('div', { class: 'sub' }, t('person.searching')));
        let list = [];
        try { list = await api.people.elsewhere(p.name); } catch (e) { host.replaceChildren(h('div', { class: 'sub' }, t('person.elseErr', { e: errText(e) }))); btn.disabled = false; return; }
        btn.remove();
        host.replaceChildren(...(list.length ? list.map((r) => h('div', { class: 'row', role: 'button', tabindex: '0', onclick: () => openElsewhere(r), onkeydown: (ev) => { if (ev.key === 'Enter') openElsewhere(r); } },
          h('div', { class: 'cv' }, r.image ? coverImg(r.image) : null),
          h('div', { class: 'grow' }, h('div', { class: 'tt' }, r.title),
            h('div', { class: 'm' }, [r.feedTitle, r.date ? fmtDate(r.date) : '', r.duration ? fmtMin(r.duration) : '', r.subscribed ? t('person.subscribed') : ''].filter(Boolean).join(' · ')))))
          : [h('div', { class: 'sub' }, t('person.elseNone'))]));
      } }, ic('search', 14), t('person.elseFind'));
      page.append(h('div', { class: 'page-h', style: 'margin-top:22px' }, h('h2', { class: 'sec', style: 'margin:0' }, t('person.elsewhere')), btn),
        h('div', { class: 'sub', style: 'margin:-4px 0 10px' }, t('person.elseHint')), host);
    }
  },

  // Discover: without a search text the top charts (200 at most, per country and category), with a search text the search results of the
  // whole Apple directory (in the fields chosen by the user, see the section 'Search'). The results are shown in a virtual grid. The bar offers
  // the country (for a search also 'All countries' - the default, because Apple has no chart list across all countries, only the search can
  // span them), the category (charts: chosen on the server, search: a filter of the results), 'hide subscribed' and the sort order.
  // A subscribed podcast is dimmed and marked on its cover; right click opens a menu (subscribe/unsubscribe, information, do not suggest again).
  async discover(route) {
    const { q, fields } = searchOf(route);
    const page = h('div', { class: 'page' }, pageHead(q ? `“${q}”` : t('nav.discover'), '\u00a0'));
    main.append(page);
    const D = state.disc, sub = page.querySelector('.sub');
    const barHost = h('div', { class: 'fbar' }), gridHost = h('div');
    page.append(barHost, gridHost);
    let results = [], vl = null;
    const countryNow = () => D.country || SET.country || 'de';
    // Country of a search: 'all' (default) or a country code
    const searchCountry = () => D.searchCountry || 'all';
    // Tile of a result; click opens the show (a preview is loaded if it is not subscribed), right click opens the menu
    const resTile = (r) => {
      const tile = h('div', { class: 'tile' + (r.showId ? ' subd' : ''), onclick: async () => {
        if (r.showId) { go({ name: 'show', id: r.showId }); return; }
        toast(t('disc.loadShow')); try { const id = await api.shows.preview(r.feedUrl); go({ name: 'show', id }); } catch (e) { toast(t('disc.feedErr', { e: errText(e) })); }
      }, oncontextmenu: (ev) => { ev.preventDefault(); resMenu(r, ev.clientX, ev.clientY); } },
      cover(r.image), h('div', { class: 't' }, r.title), h('div', { class: 'a' }, r.author || ' '));
      if (r.showId) tile.firstChild.append(h('span', { class: 'subbadge', title: t('show.subscribed'), html: icon('check', 12) }));
      return tile;
    };
    // After the subscription state of a result changed: redraw its tile (or the whole grid if subscribed ones are hidden)
    const refreshTile = (r) => { if (D.hideSub) draw(); else if (vl) vl.redrawWhere((x) => x === r); };
    // Context menu of a result: subscribe or unsubscribe (top), information, do not suggest again
    function resMenu(r, x, y) {
      popup(x, y, [
        r.showId
          ? { label: t('disc.unsub'), icon: 'trash', run: async () => { if (await unsubscribe(r.showId, r.title)) { r.showId = null; refreshTile(r); } } }
          : { label: t('disc.sub'), icon: 'plus', run: async () => {
            try { const res = await api.shows.subscribe(r.feedUrl); r.showId = res.showId; await loadShows(); updateBadges(); toast(res.duplicate ? t('dupe.added', { t: r.title }) : t('disc.added', { t: r.title })); refreshTile(r); }
            catch (e) { toast(t('disc.feedErr', { e: errText(e) })); } } },
        '-',
        { label: t('sm.info'), icon: 'info', run: async () => {
          try { let id = r.showId; if (!id) { toast(t('disc.loadShow')); id = await api.shows.preview(r.feedUrl); } openShowInfo(id); } catch (e) { toast(t('disc.feedErr', { e: errText(e) })); } } },
        { label: t('disc.block'), icon: 'close', run: async () => { await api.discover.block(r.feedUrl, r.title); results = results.filter((x2) => x2 !== r); toast(t('disc.blocked')); bar(); draw(); } },
      ]);
    }
    // Draws the grid: apply the filters (hide subscribed, categories of a search) and the sort order
    function draw() {
      if (vl) { vl.destroy(); state.lists = state.lists.filter((x) => x !== vl); vl = null; }
      gridHost.replaceChildren();
      const list = results.filter((r) => !(D.hideSub && r.showId) && !(q && D.cats.length && !r.genreIds.some((g) => D.cats.includes(g)))).sort(DISC_SORTS[D.sort] || DISC_SORTS.rank);
      sub.textContent = list.length === results.length ? t('disc.count', { n: list.length }) : t('shows.shown', { n: list.length, total: results.length });
      if (!list.length) { gridHost.append(h('div', { class: 'empty' }, results.length ? t('shows.noMatch') : t('disc.none'))); return; }
      vl = new VList({ scroller: main, source: new ArraySource(list), grid: { minW: 160, text: 44, gap: 18 }, render: (r) => resTile(r) });
      state.lists.push(vl); vl.mount(gridHost);
    }
    // The bar: country, category, hide subscribed (left) and the sort order (right)
    function bar() {
      barHost.replaceChildren();
      const countries = [...new Set([...DISC_COUNTRIES, ...(countryNow() === 'all' ? [] : [countryNow()])])].map((c) => [c, regionName(c)]).sort((x, y) => x[1].localeCompare(y[1], LOC));
      if (q) barHost.append(pillSelect(t('disc.country'), [['all', t('disc.allCountries')], ...countries], searchCountry(), (v) => { D.searchCountry = v; saveDisc(); load(); }));
      else {
        // charts: also 'All countries' (merged charts of several countries / worldwide trends of Podcast Index), then with a language filter
        barHost.append(pillSelect(t('disc.country'), [['all', t('disc.allCountries')], ...countries], countryNow(), (v) => { D.country = v; saveDisc(); bar(); load(); }));
        if (countryNow() === 'all') barHost.append(pillSelect(t('flt.lang'), [['', t('disc.allLangs')], ...DISC_LANGS.map((c) => [c, langName(c)]).sort((x, y) => x[1].localeCompare(y[1], LOC))],
          D.lang || '', (v) => { D.lang = v; saveDisc(); load(); }));
      }
      if (!q) barHost.append(pillSelect(t('flt.cat'), [[0, t('disc.allCats')], ...genreOpts(DISC_GENRES)], D.genre, (v) => { D.genre = +v; saveDisc(); load(); }));
      else {
        const ids = DISC_GENRES.filter((g) => results.some((r) => r.genreIds.includes(g)));
        keepOnly(D.cats, (x) => ids.includes(x));
        if (ids.length > 1) barHost.append(filterChip(t('flt.cat'), genreOpts(ids), D.cats, () => { saveDisc(); bar(); draw(); }));
      }
      barHost.append(h('label', { class: 'fsel chk' }, h('input', { type: 'checkbox', ...(D.hideSub ? { checked: '' } : {}), onchange: (ev) => { D.hideSub = ev.target.checked; saveDisc(); draw(); } }), t('disc.hideSub')));
      barHost.append(sortSelect(DISC_SORT_KEYS, D.sort, (v) => { D.sort = v; saveDisc(); draw(); }));
    }
    // Loads the charts / search results from the core (again after the country or the chart category changed)
    async function load() {
      if (vl) { vl.destroy(); state.lists = state.lists.filter((x) => x !== vl); vl = null; }
      gridHost.replaceChildren(h('div', { class: 'empty' }, t('disc.loading')));
      try { results = await (q ? api.search.query(q, { country: searchCountry(), fields }) : api.search.top({ country: countryNow(), genre: D.genre, lang: countryNow() === 'all' ? D.lang || '' : '' })); }
      catch (e) {
        gridHost.replaceChildren(h('div', { class: 'empty' }, h('h3', null, t('disc.noConn')), errText(e), h('div', { style: 'margin-top:12px;font-size:13px' }, t('disc.hint')),
          h('div', { style: 'margin-top:14px' }, h('button', { class: 'btn sec', onclick: load }, t('disc.retry')))));
        return;
      }
      bar(); draw();
    }
    bar();
    await load();
  },
};

// Player: playback, progress, speed, sleep timer, video stage, media keys
/* ================= Player ================= */
// Frequently used controls of the player
const el = { play: $('#p-play'), back: $('#p-back'), fwd: $('#p-fwd'), scrub: $('#scrub'), cur: $('#t-cur'), rem: $('#t-rem'), speed: $('#p-speed'), vol: $('#vol'),
  sleep: $('#p-sleep'), video: $('#p-video'), queue: $('#p-queue'), stage: $('#stage') };
setIcon(el.play, 'play', 28);
setIcon(el.sleep, 'moon', 20); setIcon(el.video, 'video', 22); setIcon(el.queue, 'queue', 22);
setIcon('#ico-search', 'search', 16); setIcon('#search-opts', 'sliders', 16); setIcon('#ico-vol', 'volume', 16);
setIcon('#stage-full', 'full', 16); setIcon('#stage-close', 'close', 16);
[el.back, el.fwd, el.play, el.video].forEach((b) => b.setAttribute('disabled', ''));
// Icon of the skip buttons with the configured number of seconds
function skipSvg(back, n) {
  const p = back ? 'M12 5a8 8 0 1 1-7.5 5.2M12 2v6L8 5z' : 'M12 5a8 8 0 1 0 7.5 5.2M12 2v6l4-3z';
  return `<svg viewBox="0 0 24 24" width="26" height="26"><path ${S} d="${p}"/><text x="12" y="16" font-size="${String(n).length > 2 ? 6.5 : 7.5}" font-weight="700" text-anchor="middle" fill="currentColor" stroke="none">${n}</text></svg>`;
}
// Adjust label and tooltip of the skip buttons to the setting
function updateSkipUI() {
  updateMenu(); // the menu names the skip distances too
  el.back.innerHTML = skipSvg(true, SET.skipBack); el.back.title = t('p.back', { n: SET.skipBack });
  el.fwd.innerHTML = skipSvg(false, SET.skipFwd); el.fwd.title = t('p.fwd', { n: SET.skipFwd });
}
// Colors the already filled part of a slider (progress/volume)
const rangeFill = (inp) => inp.style.setProperty('--v', ((inp.value - inp.min) / (inp.max - inp.min)) * 100 + '%');

// Video stage: 'big' (large picture over the main area), 'mini' (small window) or 'off' (hidden). For audio-only episodes it is always hidden.
function setStageMode(mode) { // 'big' | 'mini' | 'off'
  state.stageMode = mode;
  el.stage.classList.remove('big', 'mini', 'hidden');
  if (mode === 'off' || !state.ep || !state.ep.is_video) el.stage.classList.add('hidden');
  else el.stage.classList.add(mode);
  setIcon('#stage-size', mode === 'big' ? 'shrink' : 'expand', 16);
  document.body.classList.toggle('stage-big', el.stage.classList.contains('big')); // (the top bar stays out of the way of the large video)
  el.video.classList.toggle('on', mode !== 'off' && state.ep && state.ep.is_video);
  placeMini();
}
// The small video window can be moved (drag its title bar) and resized (drag an edge or a corner). Its place is kept in the browser
// storage as { r, b, w, h }: distance from the right edge of the window and from the top of the player bar, width and height - so it
// stays at the bottom right when the window grows. It is always kept inside the window above the player bar (MINI_GAP away from the edges).
const MINI_MIN = { w: 240, h: 160 }, MINI_GAP = 8;
let miniGeo = { r: 20, b: 16, w: 380, h: 250 };
try { const g = JSON.parse(localStorage.getItem('stageMini') || 'null'); if (g && ['r', 'b', 'w', 'h'].every((k) => Number.isFinite(g[k]))) miniGeo = g; } catch {}
// Area the small window may use: the window above the player bar
const miniArea = () => ({ w: innerWidth, h: innerHeight - $('#player').offsetHeight });
// Rectangle { x, y, w, h } of the small window for a stored place, shrunk and moved into the area if necessary
function miniRect(g) {
  const A = miniArea();
  const w = Math.max(MINI_MIN.w, Math.min(g.w, A.w - 2 * MINI_GAP)), ht = Math.max(MINI_MIN.h, Math.min(g.h, A.h - 2 * MINI_GAP));
  const x = Math.max(MINI_GAP, Math.min(A.w - g.r - w, A.w - w - MINI_GAP)), y = Math.max(MINI_GAP, Math.min(A.h - g.b - ht, A.h - ht - MINI_GAP));
  return { x, y, w, h: ht };
}
// Stored place of a rectangle
const miniGeoOf = (r) => { const A = miniArea(); return { r: A.w - r.x - r.w, b: A.h - r.y - r.h, w: r.w, h: r.h }; };
// Puts the small window at its place r (default: the stored one) - or, in the other modes, removes the place again (their position
// comes from the stylesheet)
function placeMini(r) {
  const st = el.stage.style;
  if (state.stageMode !== 'mini') { st.left = st.top = st.width = st.height = st.right = st.bottom = ''; return; }
  r = r || miniRect(miniGeo);
  Object.assign(st, { left: r.x + 'px', top: r.y + 'px', width: r.w + 'px', height: r.h + 'px', right: 'auto', bottom: 'auto' });
}
window.addEventListener('resize', () => placeMini());
// Dragging with the mouse on 'handle' (only if test(event) allows it): move(dx, dy, start rectangle) returns the new rectangle. While
// dragging the pointer is captured (the video below must not take the events); at the end the place is stored.
function miniDrag(handle, test, move) {
  handle.addEventListener('pointerdown', (ev) => {
    if (state.stageMode !== 'mini' || ev.button !== 0 || !test(ev)) return;
    ev.preventDefault();
    const r0 = el.stage.getBoundingClientRect(), x0 = ev.clientX, y0 = ev.clientY, start = { x: r0.left, y: r0.top, w: r0.width, h: r0.height };
    let last = start;
    handle.setPointerCapture(ev.pointerId);
    el.stage.classList.add('moving');
    const onMove = (e) => { last = move(e.clientX - x0, e.clientY - y0, start); placeMini(last); };
    const onUp = () => {
      handle.removeEventListener('pointermove', onMove); handle.removeEventListener('pointerup', onUp); handle.removeEventListener('pointercancel', onUp);
      el.stage.classList.remove('moving');
      miniGeo = miniGeoOf(last);
      try { localStorage.setItem('stageMini', JSON.stringify(miniGeo)); } catch {}
    };
    handle.addEventListener('pointermove', onMove); handle.addEventListener('pointerup', onUp); handle.addEventListener('pointercancel', onUp);
  });
}
// Moving: by the title bar (not its buttons)
miniDrag($('.stage-bar'), (ev) => !ev.target.closest('button'), (dx, dy, s) => {
  const A = miniArea();
  return { ...s, x: Math.max(MINI_GAP, Math.min(s.x + dx, A.w - s.w - MINI_GAP)), y: Math.max(MINI_GAP, Math.min(s.y + dy, A.h - s.h - MINI_GAP)) };
});
// Resizing: invisible handles at the four edges and corners (n = top, s = bottom, e = right, w = left); the opposite edge stays in place
for (const d of ['n', 's', 'e', 'w', 'ne', 'nw', 'se', 'sw']) {
  const hd = h('div', { class: 'stage-rs ' + d });
  el.stage.append(hd);
  miniDrag(hd, () => true, (dx, dy, s) => {
    const A = miniArea(), r = { ...s };
    if (d.includes('e')) r.w = Math.max(MINI_MIN.w, Math.min(s.w + dx, A.w - MINI_GAP - s.x));
    if (d.includes('w')) { r.w = Math.max(MINI_MIN.w, Math.min(s.w - dx, s.x + s.w - MINI_GAP)); r.x = s.x + s.w - r.w; }
    if (d.includes('s')) r.h = Math.max(MINI_MIN.h, Math.min(s.h + dy, A.h - MINI_GAP - s.y));
    if (d.includes('n')) { r.h = Math.max(MINI_MIN.h, Math.min(s.h - dy, s.y + s.h - MINI_GAP)); r.y = s.y + s.h - r.h; }
    return r;
  });
}
$('#stage-size').onclick = () => setStageMode(state.stageMode === 'big' ? 'mini' : 'big');
$('#stage-close').onclick = () => setStageMode('off');
/* ---- Picture in picture (since 3.5.5) ---- */
// The video of a video podcast in a small window of the system that stays in front of other programs. Where the WebView offers it:
// Chromium (Windows) the standard API, WebKit (macOS, iOS) its presentation mode. On Android the whole window of the program becomes the
// small window (MediaPlugin.kt): the UI then shows only the video (class 'pip-mode' while the window is that small). Linux (WebKitGTK)
// has none - the button is hidden.
const pipKind = document.pictureInPictureEnabled && media.requestPictureInPicture ? 'std'
  : typeof media.webkitSetPresentationMode === 'function' && (!media.webkitSupportsPresentationMode || media.webkitSupportsPresentationMode('picture-in-picture')) ? 'webkit'
    : api.platform === 'android' ? 'android' : '';
const pipBtn = $('#stage-pip');
if (!pipKind) pipBtn.remove(); else setIcon('#stage-pip', 'pip', 16);
const pipActive = () => (pipKind === 'std' ? !!document.pictureInPictureElement : pipKind === 'webkit' ? media.webkitPresentationMode === 'picture-in-picture' : document.body.classList.contains('pip-mode'));
async function togglePip() {
  if (!state.ep || !state.ep.is_video) return;
  try {
    if (pipKind === 'std') { if (document.pictureInPictureElement) await document.exitPictureInPicture(); else await media.requestPictureInPicture(); }
    else if (pipKind === 'webkit') media.webkitSetPresentationMode(pipActive() ? 'inline' : 'picture-in-picture');
    else if (pipKind === 'android') {
      document.body.classList.add('pip-mode');
      await api.pip({ w: media.videoWidth || 16, h: media.videoHeight || 9 });
      // (back to the normal window: the class goes when the window is large again)
      const off = () => { if (innerWidth > 520 && innerHeight > 520) { document.body.classList.remove('pip-mode'); removeEventListener('resize', off); } };
      setTimeout(() => addEventListener('resize', off), 1500);
    }
  } catch (e) { toast(t('pip.error', { e: errText(e) })); }
}
if (pipKind) pipBtn.onclick = togglePip;
$('#stage-full').onclick = () => { if (document.fullscreenElement) document.exitFullscreen(); else el.stage.requestFullscreen(); };
el.video.onclick = () => setStageMode(state.stageMode === 'off' ? 'big' : 'off');
media.addEventListener('dblclick', () => $('#stage-full').click());
media.addEventListener('click', () => togglePlay());

// Starts an episode (or pauses/resumes if it is already loaded). First saves position and listening time of the previous episode,
// then sets source and last position and removes the episode from the queue.
// at = start at this time (seconds) instead of the remembered position (chapter / transcript section, see playAt)
async function playEpisode(id, { autostart = true, at = null } = {}) {
  if (state.ep && state.ep.id === id) { if (autostart) togglePlay(); return; }
  const e = await api.eps.get(id);
  if (!e) return;
  startEpisode(e, { autostart, at });
}
// Loads an episode object into the player and starts it (autostart) - an episode of the database, or a live broadcast (e.live, see
// playLive: it has no position, statistics, chapters or bookmarks and is not remembered as the last episode)
function startEpisode(e, { autostart = true, at = null } = {}) {
  const id = e.id;
  saveProgress(true); listenTick = 0; flushListen();
  autoDeleteIfPlayed(); // the previous episode may have become played
  state.ep = e;
  state.ep.saved = !!e.saved;
  state.needsReload = false; state.lastTime = 0; loadGen++; seekTarget = null;
  media.src = mediaSrc(e);
  media.playbackRate = state.speed;
  // (where it was left; with 'autoRewind' a little earlier, depending on how long ago it was heard - see REWIND_STEPS)
  const back = SET.autoRewind !== false && e.position > 10 ? Math.max(2, e.last_played ? rewindFor(Date.now() - e.last_played) : 2) : 0;
  const start = at != null ? at : e.played ? 0 : Math.max(0, e.position - back);
  media.addEventListener('loadedmetadata', () => { if (start > 0 && Number.isFinite(media.duration) && start < media.duration - 5) media.currentTime = start; }, { once: true });
  if (!e.live) {
    try { localStorage.setItem('lastEp', String(id)); } catch {}
    if (state.queueIds.has(id)) { queueRemove(id, true); }
  }
  updateNowPlaying();
  reportPlaying();
  // a started video is shown large; one restored at program start (paused) only in the small window, so that it does not cover the view
  setStageMode(e.is_video ? (autostart ? 'big' : 'mini') : 'off');
  refreshExtras(); // chapters / transcript / panel of the new episode
  if (state.route && state.route.name === 'nowplaying') { const top = main.scrollTop; go(state.route, { replace: true, keepStage: true }).then(() => { main.scrollTop = Math.min(top, main.scrollTop); }); }
  [el.back, el.fwd, el.play].forEach((b) => b.removeAttribute('disabled'));
  if (e.is_video) el.video.removeAttribute('disabled'); else el.video.setAttribute('disabled', '');
  if (autostart) { state.wantPlay = true; media.play().catch((err) => toast(t('play.fail', { e: err.message || err }))); watchStart(false); }
  refreshRows();
}
// Redraw all visible rows (e.g. when the playback state changes)
const refreshRows = () => state.lists.forEach((l) => l.redrawWhere(() => true));
// Source of an episode: the downloaded file (from the local media server of the core, see media.rs), otherwise the address from the
// feed (streaming). Through the media server it is streamed when the podcast has a login (private feed - the server adds it, see auth.rs)
// or while the sound processing is in use (it needs media that allow it, see the section 'Sound').
// A live broadcast (e.live) is streamed in the same way, by the id of the broadcast (api.liveUrl).
const mediaSrc = (e) => (e.live ? (privateShows.has(e.show_id) || sound.src ? api.liveUrl(e.liveId) : e.audio_url)
  : e.dl_state === 'done' ? api.mediaUrl(e.id) : privateShows.has(e.show_id) || sound.src ? api.streamUrl(e.id) : fileUrl(e));
// Shows with a login (see auth.rs), loaded at the start and after changes of the shows
let privateShows = new Set();
const loadPrivateShows = async () => { try { privateShows = new Set(await api.auth.shows()); } catch {} };
// Recovery: after a connection loss the media element stays in an error state. Set the source again and resume at the last position.
// retried = this is already the second attempt of a start (see watchStart). It resumes where the playback was - or where a jump was going
// to (seekTarget: while a jump hangs, the element still reports the old position).
let seekTarget = null, loadGen = 0; // loadGen counts the loads of a source (see togglePlay)
media.addEventListener('seeking', () => { seekTarget = media.currentTime; });
media.addEventListener('seeked', () => { seekTarget = null; });
function reloadSource(autostart, retried) {
  const e = state.ep; if (!e) return;
  const cur = Number.isFinite(media.currentTime) ? media.currentTime : 0;
  const resumeAt = seekTarget != null ? seekTarget : cur > 0 ? cur : Math.max(state.lastTime || 0, e.position || 0);
  seekTarget = null; loadGen++;
  state.needsReload = false;
  media.src = mediaSrc(e);
  media.playbackRate = state.speed;
  media.addEventListener('loadedmetadata', () => { if (resumeAt > 0 && Number.isFinite(media.duration) && resumeAt < media.duration - 1) media.currentTime = resumeAt; }, { once: true });
  const gen = loadGen;
  if (autostart) { state.wantPlay = true; media.play().catch(() => { if (retried && gen === loadGen) { state.needsReload = true; toast(t('play.noConn')); } }); watchStart(!!retried); }
}
// Play/pause. If the media element is unusable after an error, the source is reloaded.
// Streaming after a pause: many podcasts lead through tracking services to addresses that are only valid for a while, and servers close
// idle connections - then playing on may hang for a long time or not start at all, without any error. Therefore a streamed episode is
// loaded anew from its feed address (at the same position) after a pause of more than RESUME_FRESH; and every start is watched (watchStart).
const RESUME_FRESH = 2 * 60e3;
let pausedAt = 0;
// Automatic rewind after a pause (since 3.5.4, setting 'autoRewind', on by default): playing on starts a little earlier, so that the
// thread is found again - the longer the pause, the further back: [pause from (ms), seconds back]. Applies to resuming a paused episode
// (button, keys, headset, lock screen) and to starting an episode where it was left (then the time since it was last heard counts).
// Not for live broadcasts. Without the setting an episode plays on exactly where it stopped.
const REWIND_STEPS = [[5e3, 1], [60e3, 3], [10 * 60e3, 6], [3600e3, 10], [864e5, 15]];
const rewindFor = (pauseMs) => { let s = 0; for (const [from, back] of REWIND_STEPS) if (pauseMs >= from) s = back; return s; };
function togglePlay() {
  if (!state.ep) return;
  if (!media.paused) { state.wantPlay = false; media.pause(); return; }
  state.wantPlay = true;
  const back = SET.autoRewind !== false && !state.ep.live && pausedAt ? rewindFor(Date.now() - pausedAt) : 0;
  if (back && Number.isFinite(media.currentTime) && media.currentTime > 0) { media.currentTime = Math.max(0, media.currentTime - back); state.lastTime = media.currentTime; }
  const stale = state.ep.dl_state !== 'done' && pausedAt && Date.now() - pausedAt > RESUME_FRESH;
  if (state.needsReload || media.error || media.networkState === HTMLMediaElement.NETWORK_NO_SOURCE || stale) { reloadSource(true); return; }
  // (a start aborted because the source was set anew - by reloadSource - is no failure)
  const gen = loadGen;
  media.play().catch((err) => { if (err && err.name === 'AbortError' && gen !== loadGen) return; if (gen === loadGen) reloadSource(true, true); });
  watchStart(false);
}
// Watches a start: if the playback has not got going after START_WAIT (time does not advance), the source is loaded once more at the same
// position; if that does not help either, the user gets a notice. Pausing meanwhile ends the watch.
const START_WAIT = 7000;
let startWatch = null;
function watchStart(retried) {
  clearTimeout(startWatch);
  const ep = state.ep, t0 = media.currentTime;
  startWatch = setTimeout(() => {
    if (!state.wantPlay || state.ep !== ep) return;
    if (cast.on) return; // (a cast device loads and reports by itself, see 'Chromecast and AirPlay')
    if (!media.paused && media.currentTime > t0 + 0.3) return; // it plays
    if (retried) { toast(t('play.noConn')); return; }
    reloadSource(true, true);
  }, START_WAIT);
}
media.addEventListener('pause', () => { pausedAt = Date.now(); });
media.addEventListener('playing', () => { pausedAt = 0; });
// When the internet connection returns and playback had been interrupted, it resumes automatically
window.addEventListener('online', () => { if (state.needsReload && state.wasPlaying) { state.wasPlaying = false; reloadSource(true); toast(t('play.restored')); } });
// Title display of the player: a click on the episode title opens its details, a click on the podcast name opens the show page
$('#np-title').onclick = () => { if (state.ep) { if (state.ep.live) { closeOverlay(); go({ name: 'show', id: state.ep.show_id }); } else openEpisode(state.ep.id); } };
$('#np-sub').onclick = () => { if (state.ep) { closeOverlay(); go({ name: 'show', id: state.ep.show_id }); } };
// Updates title display, cover, system controls (media keys/lock screen) and the window title ('Podcast - Episode')
function updateNowPlaying() {
  const e = state.ep;
  $('#np-title').textContent = e ? e.title : t('np.none');
  $('#np-sub').textContent = e ? e.show_title : ' ';
  $('#np-title').classList.toggle('lnk', !!e); $('#np-sub').classList.toggle('lnk', !!e);
  actAs($('#np-title'), !!e); actAs($('#np-sub'), !!e);
  $('#np-title').title = e ? t('np.openEp') : ''; $('#np-sub').title = e ? t('np.openShow') : '';
  $('#np-chap').title = t('p.chapters');
  $('#stage-title').textContent = e ? e.title : '';
  const a = $('#np-art'); a.replaceChildren();
  if (e && (e.image_url || e.show_image)) a.append(coverImg(e.image_url || e.show_image));
  if ('mediaSession' in navigator && e) {
    const src = e.image_url || e.show_image;
    navigator.mediaSession.metadata = new MediaMetadata({ title: e.title, artist: e.show_title, album: e.show_title, artwork: src ? [{ src: art(src), sizes: '480x480', type: 'image/jpeg' }] : [] });
  }
  // window title: 'Podcast – Episode – Podcasts' (the short name of the program comes last; without an episode the full name)
  const full = e ? `${e.show_title ? e.show_title + ' – ' : ''}${e.title} – Podcasts` : 'AUTEVICO Mediaverse Podcasts';
  document.title = full; api.setTitle(full);
}
// Listening time for the statistics: measured in real time (so not doubled at higher speed) and reported to the core in batches
let listenAcc = 0, listenTick = 0;
// Reports the collected listening time of the current episode and resets the counter
function flushListen() {
  if (listenAcc >= 1 && state.ep && !state.ep.live && SET.stats !== false) api.stats.add(state.ep.id, listenAcc);
  listenAcc = 0;
}
// The playback position is saved at most every 5 seconds (unless forced, e.g. on pause)
let lastSave = 0;
// Saves position/duration of the episode; shortly before the end (last 8 s for episodes longer than 1 minute) it counts as completely heard
function saveProgress(force, played) {
  const e = state.ep; if (!e || e.live || !Number.isFinite(media.duration)) return;
  const now = Date.now();
  if (!force && now - lastSave < 5000) return;
  lastSave = now;
  // An episode counts as played when it ended, when the last 8 seconds are reached (episodes longer than a minute), or when at least 90 %
  // were played and less than 90 seconds are left
  const left = media.duration - media.currentTime;
  const done = played || (media.duration > 60 && left < 8) || (media.currentTime >= media.duration * 0.9 && left < 90);
  api.eps.progress(e.id, media.currentTime, media.duration, done);
  e.position = done ? 0 : media.currentTime; e.duration = e.duration || Math.round(media.duration);
  // afterPlay: the episode became played during this playback -> its download may be deleted as soon as playback stops (see autoDeleteIfPlayed)
  if (done) { if (!e.played) e.afterPlay = true; e.played = 1; } else e.afterPlay = false;
}
// With the setting 'delete after playing' the download of the current episode is deleted when playback has stopped (pause, end or
// switching to another episode) after the episode became played during this playback. The core checks the setting and the keep mark.
// (It is not done while the episode is still playing, because the player still reads the file.)
function autoDeleteIfPlayed() {
  const e = state.ep;
  if (e && e.afterPlay && e.dl_state === 'done') { e.afterPlay = false; api.dl.afterPlayed(e.id); }
}
// scrubbing = the user is currently dragging the progress slider (then do not follow automatically)
let scrubbing = false;
// Updates the time displays (elapsed / remaining) and the progress slider
function paintTime() {
  const d = media.duration, at = media.currentTime;
  el.cur.textContent = fmtClock(at);
  // (a live broadcast has no end: 'LIVE' instead of the remaining time)
  el.rem.textContent = state.ep && state.ep.live ? t('live.badge') : Number.isFinite(d) ? '-' + fmtClock(d - at) : (state.ep && state.ep.duration ? '-' + fmtClock(state.ep.duration - at) : '0:00');
  if (!scrubbing && Number.isFinite(d) && d > 0) { el.scrub.value = (at / d) * 1000; rangeFill(el.scrub); }
}
// Events of the media element: timeupdate (running playback: count listening time, remember position, update display),
// play/pause (icon, saving, report listening time), error (connection lost -> remember and show a notice), ended (episode finished)
media.addEventListener('timeupdate', () => {
  if (!media.paused && SET.stats !== false) { const n = performance.now(); if (listenTick && n - listenTick < 3000) listenAcc += (n - listenTick) / 1000; listenTick = n; if (listenAcc >= 15) flushListen(); } if (media.currentTime > 0) state.lastTime = media.currentTime; paintTime(); saveProgress(false); });
media.addEventListener('durationchange', paintTime);
media.addEventListener('play', () => { reportPlaying(); listenTick = 0; setIcon(el.play, 'pause', 28); if ('mediaSession' in navigator) navigator.mediaSession.playbackState = 'playing'; refreshRows(); });
media.addEventListener('pause', () => { reportPlaying(); listenTick = 0; flushListen(); setIcon(el.play, 'play', 28); saveProgress(true); autoDeleteIfPlayed(); if ('mediaSession' in navigator) navigator.mediaSession.playbackState = 'paused'; refreshRows(); });
// Error (e.g. connection loss): remember that the source has to be reloaded and inform the user; pressing Play resumes
media.addEventListener('error', () => {
  if (!state.ep) return;
  state.wasPlaying = !media.paused || state.wasPlaying;
  state.needsReload = true;
  saveProgress(true);
  setIcon(el.play, 'play', 28);
  toast(t('play.interrupted'));
});
media.addEventListener('playing', () => { state.wasPlaying = false; });
// Episode finished: mark as played and - if present - start the next episode from the queue (unless the sleep timer 'at end of episode' is set)
media.addEventListener('ended', async () => {
  state.wantPlay = false;
  // (a live stream that ends: the broadcast is over - nothing to mark, the queue is not continued)
  if (state.ep && state.ep.live) { setIcon(el.play, 'play', 28); toast(t('live.over')); return; }
  listenTick = 0; flushListen();
  saveProgress(true, true);
  patchEpisode(state.ep.id, { played: 1, position: 0 });
  autoDeleteIfPlayed();
  // (a timer at the end of the episode - or at the end of chapters that end with the episode - stops here)
  if (state.sleep === 'end' || isChapterSleep()) { if (isChapterSleep()) toast(t('sleep.fired')); setSleep(null); return; }
  let next = await api.queue.pop();
  // (nothing in 'Up next': in a local podcast - an audio book - the next file follows, see local.rs)
  if (!next && isLocalEp(state.ep)) next = await api.local.next(state.ep.id).catch(() => null);
  if (next) {
    state.queueIds.delete(next); state.ep = null;
    await playEpisode(next);
    // Notification 'next episode' (only while the program is not in the foreground)
    if (SET.notifyNext !== false && !document.hasFocus() && state.ep) notify(t('notify.next'), `${state.ep.title} – ${state.ep.show_title}`);
  } else { setIcon(el.play, 'play', 28); }
});
// Controls: play, skip buttons, progress slider, volume
el.play.onclick = togglePlay;
// Jumps by s seconds (negative = back), limited to start/end
const seekBy = (s) => { if (state.ep && Number.isFinite(media.duration)) media.currentTime = Math.min(media.duration, Math.max(0, media.currentTime + s)); };
el.back.onclick = () => seekBy(-SET.skipBack); el.fwd.onclick = () => seekBy(SET.skipFwd);
el.scrub.addEventListener('pointerdown', () => { scrubbing = true; });
el.scrub.addEventListener('input', () => { rangeFill(el.scrub); if (Number.isFinite(media.duration)) el.cur.textContent = fmtClock((el.scrub.value / 1000) * media.duration); });
el.scrub.addEventListener('change', () => { if (Number.isFinite(media.duration)) media.currentTime = (el.scrub.value / 1000) * media.duration; scrubbing = false; });
// The volume is saved when it is changed
el.vol.addEventListener('input', () => { media.volume = +el.vol.value; rangeFill(el.vol); try { localStorage.setItem('vol', el.vol.value); } catch {} });
// Restore the saved volume and speed (in the browser storage, convenience only)
try { const v = localStorage.getItem('vol'); if (v != null) { el.vol.value = v; media.volume = +v; } const sp = parseFloat(localStorage.getItem('speed')); if (sp) state.speed = sp; } catch {}
rangeFill(el.vol); rangeFill(el.scrub);
// Speed as text, e.g. '1.5x' (decimal separator depends on the language)
const fmtSpeed = (s) => numFmt.format(s) + '×';
// Menu for choosing the playback speed (0.25x to 2x)
el.speed.onclick = (ev) => {
  const r = el.speed.getBoundingClientRect();
  popup(r.left - 40, r.top - 300, SPEEDS.map((s) => ({ label: fmtSpeed(s) + (s === state.speed ? '  ✓' : ''), run: () => setSpeed(s) })));
};
const SPEEDS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
function setSpeed(s) { state.speed = s; media.playbackRate = s; el.speed.textContent = fmtSpeed(s); try { localStorage.setItem('speed', s); } catch {} }
// After a source has loaded the browser resets the speed - apply it again here
media.addEventListener('loadedmetadata', () => { media.playbackRate = state.speed; });

// Sleep timer: pauses after n minutes, at the end of the episode ('end') or - since 3.5.5 - at the end of the current chapter or after
// 2 or 3 chapters ('ch1' .. 'ch3'; only offered when the playing episode has chapters). A chapter timer is a place in the episode
// (sleepCh: the start of the chapter after the last one to hear, Infinity = the end of the episode), checked on every time update; it
// belongs to its episode (sleepChEp) and ends without a word when another episode is loaded. Jumping around inside the episode does not
// move the place.
// With the setting 'sleepFade' (off by default) the volume sinks slowly during the last SLEEP_FADE seconds of a timer in minutes, and a bar
// offers to extend it by SLEEP_EXTEND minutes; a key, the bar's button, the menu of the timer and - on Android with the setting
// 'sleepShake' - shaking the phone extend it too (the volume comes back at once). The volume itself (the slider) is never changed: the fade
// works on the volume of the media element (with the slider as its maximum).
const SLEEP_FADE = 60, SLEEP_EXTEND = 5;
let sleepTimer = null, sleepEnd = 0, fadeTick = null, fadeBar = null, sleepCh = Infinity, sleepChEp = 0;
const isChapterSleep = () => typeof state.sleep === 'string' && state.sleep.startsWith('ch');
// Set/clear (null) the timer and confirm (quiet = without a message)
function setSleep(v, quiet) {
  clearTimeout(sleepTimer); stopFade(); state.sleep = v; el.sleep.classList.toggle('on', !!v);
  if (typeof v === 'number') armSleep(v * 60000);
  let n = 0;
  if (typeof v === 'string' && v.startsWith('ch')) {
    // (n chapters including the current one: up to the start of the chapter n places further on; none there - the end of the episode)
    n = +v.slice(2) || 1;
    const list = state.chapters, next = list[chapterAt(list, media.currentTime) + n];
    sleepCh = next ? next.start : Infinity; sleepChEp = state.ep ? state.ep.id : 0;
  }
  if (v && !quiet) toast(v === 'end' ? t('sleep.setEnd') : n === 1 ? t('sleep.setChapter') : n ? t('sleep.setChapters', { n }) : t('sleep.setMin', { n: v }));
  shakeWatch();
}
// The chapter timer: reached its place (a little before, the time updates come about four times a second) - pause
media.addEventListener('timeupdate', () => {
  if (!isChapterSleep() || !Number.isFinite(sleepCh)) return;
  if (!state.ep || state.ep.id !== sleepChEp) { setSleep(null, true); return; }
  if (media.currentTime >= sleepCh - 0.3) sleepFire();
});
// Starts the timer for ms milliseconds (with the fade: it fires SLEEP_FADE seconds earlier and fades until the end)
function armSleep(ms) {
  clearTimeout(sleepTimer);
  sleepEnd = Date.now() + ms;
  const fade = SET.sleepFade === true ? SLEEP_FADE * 1000 : 0;
  sleepTimer = setTimeout(fade ? startFade : sleepFire, Math.max(0, ms - fade));
}
// The timer has run out: pause, restore the volume
// A timer chosen by the user in the menu: set, and remembered as the one the automatic sleep timer starts (since 3.5.6, see autoSleep)
function chooseSleep(v) {
  setSleep(v);
  if (v && SET.sleepLast !== v) saveSetting({ sleepLast: v });
}
// The name of a timer value (minutes, 'end', 'ch1'-'ch3') for the settings and the notice of the automatic sleep timer
const sleepName = (v) => (v === 'end' ? t('sleep.end') : v === 'ch1' ? t('sleep.chapter') : typeof v === 'string' && v.startsWith('ch') ? t('sleep.chapters', { n: +v.slice(2) }) : t('sleep.min', { n: +v || 30 }));
// Is the time of day (now) between two times 'HH:MM' (the span may cross midnight; equal times = the whole day)?
function inTimeWindow(from, to, d = new Date()) {
  const m = (s) => { const [a, b] = String(s || '0:0').split(':').map(Number); return (a || 0) * 60 + (b || 0); };
  const now = d.getHours() * 60 + d.getMinutes(), f = m(from), e = m(to);
  return f === e || (f < e ? now >= f && now < e : now >= f || now < e);
}
// Automatic sleep timer (since 3.5.6, setting autoSleep; off by default): when playback starts between autoSleepFrom and autoSleepTo and
// no timer runs, the timer chosen last (sleepLast) starts by itself. A notice at the bottom says so and offers 'Cancel' (shown for 12
// seconds); a cancelled automatic timer does not start again for the rest of that night (autoSleepSkip: until the end of the window).
let autoSleepSkip = 0, autoSleepBar = null;
function autoSleep() {
  if (!SET.autoSleep || state.sleep || !state.ep || state.ep.live || Date.now() < autoSleepSkip) return;
  if (!inTimeWindow(SET.autoSleepFrom, SET.autoSleepTo)) return;
  const v = SET.sleepLast || 30;
  setSleep(v, true);
  if (autoSleepBar) autoSleepBar.remove();
  const bar = autoSleepBar = h('div', { class: 'sleep-fade auto-sleep', role: 'status' }, ic('moon', 16), h('span', null, t('sleep.auto', { v: sleepName(v) })),
    h('button', { class: 'btn sm', onclick: () => {
      setSleep(null, true); bar.remove(); toast(t('sleep.autoOff'));
      // (until the end of the window: the next time 'to' comes)
      const [a, b] = String(SET.autoSleepTo || '06:00').split(':').map(Number), end = new Date(); end.setHours(a || 0, b || 0, 0, 0);
      if (end <= new Date()) end.setDate(end.getDate() + 1);
      autoSleepSkip = end.getTime();
    } }, t('info.cancel')));
  document.body.append(bar);
  if (typeof announce === 'function') announce(t('sleep.auto', { v: sleepName(v) }), false);
  setTimeout(() => { bar.remove(); if (autoSleepBar === bar) autoSleepBar = null; }, SET.toastLong ? 25000 : 12000);
}
media.addEventListener('play', autoSleep);
function sleepFire() {
  state.wantPlay = false; media.pause(); setSleep(null, true); toast(t('sleep.fired'));
}
// The fade (see above): the volume of the element goes down with the time that is left; the bar shows the seconds
function startFade() {
  stopFade();
  const secs = h('span');
  fadeBar = h('div', { class: 'sleep-fade', role: 'status' }, ic('moon', 16), h('span', null, t('sleep.fading')), secs,
    h('button', { class: 'btn sm', onclick: () => sleepExtend() }, t('sleep.extend', { n: SLEEP_EXTEND })));
  document.body.append(fadeBar);
  const tick = () => {
    const left = sleepEnd - Date.now();
    if (left <= 0) { sleepFire(); return; }
    secs.textContent = Math.ceil(left / 1000) + ' s';
    // (a gentle curve: at first the volume drops slowly, at the end quickly)
    const f = Math.max(0, Math.min(1, left / (SLEEP_FADE * 1000)));
    media.volume = Math.max(0, Math.min(1, +el.vol.value * f * f));
  };
  tick(); fadeTick = setInterval(tick, 200);
}
// Ends the fade and gives back the volume of the slider
function stopFade() {
  if (fadeTick == null && !fadeBar) return;
  clearInterval(fadeTick); fadeTick = null;
  if (fadeBar) { fadeBar.remove(); fadeBar = null; }
  media.volume = +el.vol.value;
}
// Extends a running timer in minutes by SLEEP_EXTEND minutes (from now when it was fading)
function sleepExtend() {
  if (typeof state.sleep !== 'number') return;
  const fading = fadeTick != null;
  stopFade();
  armSleep(Math.max(0, sleepEnd - Date.now()) + SLEEP_EXTEND * 60000);
  toast(t('sleep.extended', { n: SLEEP_EXTEND }) + (fading ? '' : ' · ' + t('sleep.left', { n: Math.ceil((sleepEnd - Date.now()) / 60000) })));
}
// While it fades, any key extends the timer (the key does nothing else then)
document.addEventListener('keydown', (e) => {
  if (fadeTick == null || ['Shift', 'Control', 'Alt', 'Meta'].includes(e.key)) return;
  e.preventDefault(); e.stopImmediatePropagation(); sleepExtend();
}, true);
// Android: the shake sensor runs only while a timer in minutes is set and the setting is on (see shake in MediaPlugin.kt)
let shakeOn = false;
function shakeWatch() {
  const on = api.platform === 'android' && SET.sleepShake === true && typeof state.sleep === 'number';
  if (on !== shakeOn) { shakeOn = on; api.shake(on).catch(() => {}); }
}
// Menu for the sleep timer (with a running timer in minutes: the time left and 'extend')
el.sleep.onclick = () => {
  const r = el.sleep.getBoundingClientRect();
  const running = typeof state.sleep === 'number';
  // (chapters of the playing episode: the end of this chapter, and after 2 / 3 chapters while there are that many left)
  const list = state.ep && !state.ep.live ? state.chapters : [], at = chapterAt(list, media.currentTime);
  const chItems = list.length ? [1, 2, 3].filter((n) => n === 1 || at + n <= list.length)
    .map((n) => ({ label: (n === 1 ? t('sleep.chapter') : t('sleep.chapters', { n })) + (state.sleep === 'ch' + n ? '  ✓' : ''), run: () => chooseSleep('ch' + n) })) : [];
  const items = [
    ...(running ? [{ label: t('sleep.left', { n: Math.max(1, Math.ceil((sleepEnd - Date.now()) / 60000)) }) + ' · ' + t('sleep.extend', { n: SLEEP_EXTEND }), icon: 'plus', run: sleepExtend }, '-'] : []),
    { label: t('sleep.off'), run: () => setSleep(null) }, ...[5, 15, 30, 45, 60].map((m) => ({ label: t('sleep.min', { n: m }), run: () => chooseSleep(m) })),
    { label: t('sleep.end') + (state.sleep === 'end' ? '  ✓' : ''), run: () => chooseSleep('end') }, ...(chItems.length ? ['-', ...chItems] : [])];
  popup(r.left - 80, r.top - (running ? 310 : 250) - chItems.length * 36 - (chItems.length ? 10 : 0), items);
};
// The 'Up next' button opens the queue
el.queue.onclick = () => go({ name: 'nowplaying' });

/* ---- Settings of the equalizer (tab 'Podcasts', section 'Playback') ---- */
// (row and sel: the helpers of the settings window, see openSettings)
// dB value of a band as shown ('+3 dB', '−9 dB' with a real minus sign)
const fmtDb = (v) => (v > 0 ? '+' : v < 0 ? '−' : '') + Math.abs(v) + ' dB';
function eqSection(row, sel) {
  const host = h('div', { class: 'eq-box' });
  const paint = () => {
    const curve = eqCurve() || [0, 0, 0, 0, 0];
    const on = SET.eq && SET.eq !== 'off';
    const sliders = EQ_FREQS.map((f, i) => {
      const val = h('span', { class: 'eq-v' }, fmtDb(curve[i]));
      const label = f >= 1000 ? f / 1000 + ' kHz' : f + ' Hz';
      const inp = h('input', { type: 'range', min: '-12', max: '12', step: '1', value: String(curve[i]), 'aria-label': t('eq.band', { f: label }), 'aria-valuetext': val.textContent,
        ...(on ? {} : { disabled: '' }),
        oninput: (ev) => {
          const b = (eqCurve() || [0, 0, 0, 0, 0]).slice(); b[i] = +ev.target.value;
          val.textContent = fmtDb(b[i]); ev.target.setAttribute('aria-valuetext', val.textContent);
          SET.eqBands = b; if (SET.eq !== 'custom') { SET.eq = 'custom'; presetSel.value = 'custom'; }
          eqSetGains(b);
        },
        onchange: async () => { await saveSetting({ eq: 'custom', eqBands: SET.eqBands }); soundApply(); } });
      // (horizontal sliders, one row per band: vertical range inputs are not drawn by every WebView)
      return h('label', { class: 'eq-band' }, h('span', { class: 'eq-f' }, label), inp, val);
    });
    const presetSel = sel(SET.eq || 'off', ['off', ...Object.keys(EQ_PRESETS), 'custom'].map((k) => [k, t('eq.p.' + k)]), async (v) => {
      // (choosing 'own curve' starts from the curve heard last)
      const upd = { eq: v };
      if (v === 'custom' && SET.eq && EQ_PRESETS[SET.eq]) upd.eqBands = EQ_PRESETS[SET.eq].slice();
      await saveSetting(upd); soundApply(); paint();
    });
    presetSel.setAttribute('aria-label', t('eq.title'));
    host.replaceChildren(row(t('eq.title'), presetSel), h('div', { class: 'eq-bands' + (on ? '' : ' off') }, sliders), h('div', { class: 'set-hint flat' }, t('eq.hint')));
  };
  paint();
  return host;
}

/* ================= Sound: even loudness and clearer voices ================= */
// Two settings in the tab 'Podcasts' (both off by default):
//   audioLevel  'Even out loudness': a compressor lifts quiet passages and tames loud ones, a gain brings the result up to a common level
//               and a limiter catches peaks - quiet and loud podcasts (and speakers within one episode) sound about equally loud
//   voiceBoost  'Clearer voices': a high-pass removes rumble below 80 Hz, a slight cut around 200 Hz reduces boom and a lift around
//               2.5 kHz makes speech easier to understand
// Both work with the Web Audio API: the media element becomes the source of an AudioContext and its sound passes through the nodes.
// Web Audio only gets the samples of media that allow it (CORS) - otherwise it plays silence. So once the graph exists, every episode is
// played through the local media server (downloads and streams, see mediaSrc and media.rs), whose answers allow it, and the element asks
// with crossOrigin='anonymous'. The graph is only built when one of the settings is switched on (a media element cannot be taken out of an
// AudioContext again: after switching both off the sound goes straight through it, without processing).
const sound = { ctx: null, src: null, nodes: [], eq: null };
// Equalizer (since 3.5.1; setting 'eq', per device): five bands - a low shelf at 100 Hz, peaks at 300 Hz, 1 kHz and 3 kHz, a high shelf
// at 8 kHz - with the gains of a preset or of the own curve 'eqBands' (dB, -12 to +12). A gain in front lowers the level by part of the
// largest lift, so that lifted bands do not clip. It sits after 'clearer voices' and before 'even out loudness' (the compressor then
// evens out what the equalizer lifted).
const EQ_FREQS = [100, 300, 1000, 3000, 8000];
const EQ_PRESETS = { voice: [-4, -1, 1, 3, 1], lessBass: [-9, -4, 0, 0, 0], moreBass: [6, 3, 0, 0, 0], headphones: [2, 0, -1, 1, 3], small: [-8, -3, 1, 3, 2] };
const eqCurve = () => (SET.eq === 'custom' ? (Array.isArray(SET.eqBands) ? SET.eqBands : [0, 0, 0, 0, 0]) : EQ_PRESETS[SET.eq] || null);
// The gains of the existing equalizer set anew (while a slider moves: no rebuilding of the chain, no click in the sound)
function eqSetGains(bands) {
  if (!sound.eq) return;
  sound.eq.bands.forEach((f, i) => { f.gain.value = bands[i] || 0; });
  sound.eq.pre.gain.value = Math.pow(10, -Math.max(0, ...bands) * 0.7 / 20);
}
// Builds the AudioContext (once) and connects the nodes for the current settings
function soundApply() {
  const curve = eqCurve();
  const want = SET.audioLevel === true || SET.voiceBoost === true || !!curve;
  if (!sound.src) {
    if (!want) return;
    const AC = window.AudioContext || window.webkitAudioContext;
    if (!AC) return;
    try {
      media.crossOrigin = 'anonymous';
      sound.ctx = new AC();
      sound.src = sound.ctx.createMediaElementSource(media);
    } catch { sound.ctx = null; sound.src = null; media.removeAttribute('crossorigin'); return; }
    applySink();
    // the loaded episode is loaded again through the media server (at the same position; playing on if it played)
    if (state.ep && !cast.on) {
      const playing = !media.paused;
      reloadSource(playing);
      if (!playing) state.needsReload = false;
    }
  }
  const ctx = sound.ctx;
  sound.src.disconnect(); sound.nodes.forEach((n) => n.disconnect()); sound.nodes = [];
  const chain = [];
  if (SET.voiceBoost === true) {
    const hp = ctx.createBiquadFilter(); hp.type = 'highpass'; hp.frequency.value = 80; hp.Q.value = 0.7;
    const low = ctx.createBiquadFilter(); low.type = 'peaking'; low.frequency.value = 200; low.Q.value = 1; low.gain.value = -2;
    const pres = ctx.createBiquadFilter(); pres.type = 'peaking'; pres.frequency.value = 2500; pres.Q.value = 0.9; pres.gain.value = 4;
    chain.push(hp, low, pres);
  }
  sound.eq = null;
  if (curve) {
    const pre = ctx.createGain();
    const bands = EQ_FREQS.map((f, i) => {
      const b = ctx.createBiquadFilter();
      b.type = i === 0 ? 'lowshelf' : i === EQ_FREQS.length - 1 ? 'highshelf' : 'peaking';
      b.frequency.value = f; if (b.type === 'peaking') b.Q.value = 1;
      return b;
    });
    sound.eq = { pre, bands };
    eqSetGains(curve);
    chain.push(pre, ...bands);
  }
  if (SET.audioLevel === true) {
    const comp = ctx.createDynamicsCompressor();
    comp.threshold.value = -30; comp.knee.value = 20; comp.ratio.value = 5; comp.attack.value = 0.005; comp.release.value = 0.3;
    const gain = ctx.createGain(); gain.gain.value = 2.2; // (about +7 dB: the compressed sound brought back to a full level)
    const lim = ctx.createDynamicsCompressor();
    lim.threshold.value = -3; lim.knee.value = 0; lim.ratio.value = 20; lim.attack.value = 0.001; lim.release.value = 0.1;
    chain.push(comp, gain, lim);
  }
  let node = sound.src;
  for (const n of chain) { node.connect(n); node = n; }
  node.connect(ctx.destination);
  sound.nodes = chain;
}
// An AudioContext created without a click of the user starts suspended: it is resumed when the playback starts
media.addEventListener('play', () => { if (sound.ctx && sound.ctx.state !== 'running') sound.ctx.resume().catch(() => {}); });

// Media keys/system controls (Media Session API): play, pause, skip
// (the handlers below make the media keys and the operating system controls work)
if ('mediaSession' in navigator) {
  const ms = navigator.mediaSession;
  // (through togglePlay, so that playing on after a pause gets the same recovery as the play button)
  ms.setActionHandler('play', () => { if (media.paused) togglePlay(); });
  ms.setActionHandler('pause', () => { if (!media.paused) togglePlay(); });
  ms.setActionHandler('seekbackward', () => seekBy(-SET.skipBack));
  ms.setActionHandler('seekforward', () => seekBy(SET.skipFwd));
  ms.setActionHandler('previoustrack', () => seekBy(-SET.skipBack));
  ms.setActionHandler('nexttrack', () => seekBy(SET.skipFwd));
  ms.setActionHandler('seekto', (d) => { media.currentTime = d.seekTime; });
}
// Keyboard shortcuts of the player, changeable in the settings (tab 'Keyboard', setting 'keys' = { action: combination }, only the
// changed ones; '' = no key). A combination is written as the modifiers and the physical key (KeyboardEvent.code), e.g. 'Space',
// 'Shift+KeyB', 'Ctrl+Alt+ArrowRight'. Not inside text fields; plain arrow keys stay with a focused slider.
const KEY_ACTIONS = [
  ['play', 'Space', () => togglePlay()],
  ['back', 'ArrowLeft', () => seekBy(-SET.skipBack)],
  ['fwd', 'ArrowRight', () => seekBy(SET.skipFwd)],
  ['next', '', () => skipToNext()],
  ['bookmark', 'KeyB', () => { if (state.ep) addBookmark(false); }],
  ['share', '', () => { if (state.ep && !state.ep.live) shareEpisode(state.ep.id, media.currentTime); }],
  ['speedUp', '', () => setSpeed(SPEEDS[Math.min(SPEEDS.length - 1, SPEEDS.indexOf(state.speed) + 1)] || 1)],
  ['speedDown', '', () => setSpeed(SPEEDS[Math.max(0, SPEEDS.indexOf(state.speed) - 1)] || 1)],
  ['volUp', '', () => stepVolume(0.1)],
  ['volDown', '', () => stepVolume(-0.1)],
  ['mute', '', () => { media.muted = !media.muted; toast(t(media.muted ? 'keys.muted' : 'keys.unmuted')); }],
  ['sleep', '', () => el.sleep.click()],
  ['search', '', () => menuCommand('search')],
  // (since 3.5.6, without keys until the user assigns some) subtitles of the video, read-along view
  ['subs', '', () => toggleSubs()],
  ['readAlong', '', () => (ra ? closeReadAlong() : openReadAlong())],
  // rating of the episode in the player (since 3.4.0, without keys until the user assigns some); rate0 removes the rating
  ...[1, 2, 3, 4, 5, 0].map((n) => ['rate' + n, '', () => { if (state.ep && !state.ep.live) setRating(state.ep, n); }]),
  // accessibility (a11y.js): F6 = next area (sidebar, content, player); jump to the player
  ['region', 'F6', () => nextArea()],
  ['toPlayer', '', () => focusArea('player')],
  // (since 3.5.4, without keys until the user assigns some) chapters of the playing episode: previous (or the start of the current one
  // if it began more than 3 seconds ago) and next; the side panel with chapters / transcript; Now Playing; the mini player; mark the
  // playing episode as played; copy a quote of the transcript at the current place (see shareQuote)
  ['chapPrev', '', () => jumpChapter(-1)],
  ['chapNext', '', () => jumpChapter(1)],
  ['chapters', '', () => el.chap.onclick()],
  ['transcript', '', () => el.trans.onclick()],
  ['nowPlaying', '', () => { closeOverlay(); go({ name: 'nowplaying' }); }],
  ['mini', '', () => menuCommand('mini')],
  ['quote', '', () => quoteNow()],
  // (since 3.5.5) a chapter of one's own at the current place (see addOwnChapter)
  ['chapAdd', '', () => { if (state.ep) addOwnChapter(state.ep.id); }],
  ['played', '', async () => { const e = state.ep; if (!e || e.live) return; await api.eps.setPlayed(e.id, true); patchEpisode(e.id, { played: 1, position: 0 }); toast(t('keys.playedDone')); }],
];
// Jumps to the previous (d = -1) or next (d = 1) chapter of the playing episode
function jumpChapter(d) {
  const list = state.chapters; if (!state.ep || !list.length) return;
  const i = chapterAt(list, media.currentTime);
  const to = d > 0 ? list[i + 1] : (i >= 0 && media.currentTime - list[i].start > 3 ? list[i] : list[Math.max(0, i - 1)]);
  if (to) media.currentTime = to.start;
}
// Combinations the program itself uses (menu commands, text editing, focus): they cannot be assigned
const KEY_RESERVED = /^(?:(?:Ctrl|Meta)\+(?:Shift\+)?(?:KeyF|Comma|KeyN|KeyR|KeyQ|KeyW|KeyH|KeyM|KeyC|KeyV|KeyX|KeyA|KeyZ|KeyY|Digit[1-9]|ArrowLeft|ArrowRight)|(?:Shift\+)?(?:Tab|Escape|Enter|F1|F5))$/;
const keyOf = (action) => { const k = SET.keys && typeof SET.keys[action] === 'string' ? SET.keys[action] : null; return k != null ? k : (KEY_ACTIONS.find((a) => a[0] === action) || [])[1] || ''; };
const comboOf = (e) => (['Control', 'Alt', 'Shift', 'Meta'].includes(e.key) || !e.code ? '' :
  [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Meta', e.code].filter(Boolean).join('+'));
// Readable form of a combination: 'Shift+KeyB' -> 'Shift + B', 'Meta' -> '⌘' on macOS
function keyLabel(combo) {
  if (!combo) return t('keys.none');
  const mac = api.platform === 'darwin';
  return combo.split('+').map((p) => ({ Ctrl: mac ? '⌃' : 'Ctrl', Alt: mac ? '⌥' : 'Alt', Shift: mac ? '⇧' : 'Shift', Meta: mac ? '⌘' : 'Win',
    Space: t('keys.space'), ArrowLeft: '←', ArrowRight: '→', ArrowUp: '↑', ArrowDown: '↓', Comma: ',', Period: '.', Minus: '-', Equal: '=',
    Slash: '/', Backslash: '\\', Semicolon: ';', Quote: "'", BracketLeft: '[', BracketRight: ']', Backquote: '`' })[p]
    || p.replace(/^Key|^Digit|^Numpad/, (m) => (m === 'Numpad' ? 'Num ' : ''))).join(mac ? '' : ' + ');
}
let keyRecording = false; // (while the settings record a combination, the shortcuts are off)
document.addEventListener('keydown', (e) => {
  if (keyRecording || e.repeat && e.code !== 'ArrowLeft' && e.code !== 'ArrowRight') return;
  const a = document.activeElement;
  if (/INPUT|TEXTAREA|SELECT/.test(a.tagName) && a.type !== 'range' && a.type !== 'checkbox') return;
  if (a.isContentEditable || overlay.querySelector('.sheet-back')) return;
  const combo = comboOf(e); if (!combo) return;
  // (a control that has the keyboard focus keeps Space/Enter for itself - only after a mouse click they stay with the player)
  if ((combo === 'Space' || combo === 'Enter') && a !== document.body && a.matches(':focus-visible')) return;
  if (/^Arrow/.test(combo) && e.target.matches('input[type=range]')) return;
  const act = KEY_ACTIONS.find(([id]) => keyOf(id) === combo);
  if (act) { e.preventDefault(); act[2](); }
});
// Volume up/down in steps (the slider of the player follows)
function stepVolume(d) { el.vol.value = Math.max(0, Math.min(1, +el.vol.value + d)).toFixed(2); el.vol.dispatchEvent(new Event('input')); toast(t('keys.volume', { n: Math.round(+el.vol.value * 100) })); }
// Next episode of 'Up next' right away (as at the end of an episode)
async function skipToNext() {
  const next = await api.queue.pop();
  if (!next) { toast(t('keys.noNext')); return; }
  saveProgress(true); state.queueIds.delete(next);
  await playEpisode(next);
}

// Sharing an episode (since 3.2.0): text and links to copy (or the share sheet of the system where the WebView offers one). With a time
// the address of the audio file gets '#t=<seconds>' (media fragment: browsers and many players start there); the web page of the episode
// has no standard for a time, so it is given as it is.
function parseClock(v) {
  const p = String(v).trim().split(':').map((x) => x.trim());
  if (!p.length || p.length > 3 || p.some((x) => !/^\d+$/.test(x))) return null;
  return p.reduce((acc, x) => acc * 60 + +x, 0);
}
async function copyText(text) {
  try { await navigator.clipboard.writeText(text); }
  catch { const ta = h('textarea', {}); ta.value = text; document.body.append(ta); ta.select(); try { document.execCommand('copy'); } catch {} ta.remove(); }
  toast(t('share.copied'));
}
async function shareEpisode(id, at) {
  const e = await api.eps.get(id); if (!e) return;
  closeOverlay();
  let from = at > 1 ? Math.floor(at) : 0;
  const web = (u) => (u && /^https?:\/\//i.test(u) ? u : '');
  const useT = h('input', { type: 'checkbox', ...(from ? { checked: '' } : {}) });
  const time = h('input', { class: 'inp share-time', value: fmtClock(from), 'aria-label': t('share.time') });
  const audio = () => { const u = web(e.audio_url).split('#')[0]; return u && useT.checked && from ? u + '#t=' + from : u; };
  const text = () => [e.title + ' – ' + e.show_title + (useT.checked && from ? ' (' + t('share.at', { t: fmtClock(from) }) + ')' : ''), web(e.link), audio()].filter(Boolean).join('\n');
  const prev = h('textarea', { class: 'inp share-prev', readonly: '', rows: 4 });
  const paint = () => { prev.value = text(); };
  time.addEventListener('input', () => { const v = parseClock(time.value); if (v != null) { from = v; useT.checked = v > 0; paint(); } });
  useT.addEventListener('change', paint);
  paint();
  const btns = [
    h('button', { class: 'btn sec', onclick: () => copyText(text()) }, t('share.copyText')),
    h('button', { class: 'btn' + (navigator.share ? ' sec' : ''), onclick: () => copyText(audio() || web(e.link) || text()) }, t('share.copyLink')),
  ];
  if (navigator.share) btns.push(h('button', { class: 'btn', onclick: () => navigator.share({ title: e.title, text: text() }).catch(() => {}) }, t('share.system')));
  const back = h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target === back) back.remove(); } },
    h('div', { class: 'sheet share', role: 'dialog' },
      h('button', { class: 'icon-btn x', title: t('set.close'), html: icon('close', 18), onclick: () => back.remove() }),
      h('h2', null, t('share.title')),
      h('div', { class: 'share-ep' }, h('b', null, e.title), h('span', { class: 'muted' }, e.show_title)),
      h('label', { class: 'set-check share-at' }, useT, t('share.from'), time),
      prev,
      privateShows.has(e.show_id) ? h('div', { class: 'set-hint' }, t('share.private')) : null,
      h('div', { class: 'btns end' }, btns)));
  overlay.append(back);
}

// On closing, still save the position and listening time
window.addEventListener('beforeunload', () => { saveProgress(true); flushListen(); });

// Queue 'Up next'
/* ================= Queue ================= */
// Insert an episode at the front (next=true) or the back of the queue
async function queueAdd(id, next) { await api.queue.add(id, next); state.queueIds.add(id); toast(next ? t('queue.next') : t('queue.added')); }
// Remove an episode from the queue (silent: without a message)
// (silent = the episode starts playing: no change of the user - the queue stays the playlist it was started from)
async function queueRemove(id, silent) { await api.queue.remove(id, !!silent); state.queueIds.delete(id); if (!silent) toast(t('queue.removed')); }

// Events from the core: data changes, downloads, update progress
/* ================= Events from the core ================= */
// Counter behind 'Shows' in the sidebar
function updateBadges() {
  const n = state.shows.length;
  const b = $('#bd-shows'); if (b) b.textContent = n || '';
}
// The core reports data changes in batches, with what changed (kinds, see data_changed in core.rs). The view is never built
// anew for that (it would jump and stutter): the episode lists update themselves in place (refreshLists - only changed rows are drawn
// again, the scroll position stays), the rest of a view is updated by its own function (state.viewRefresh). Only 'Recommendations' is
// built anew - and only if subscriptions, episodes or feeds changed, not for 'Up next', playlists or downloads.
let changeTimer, changeKinds = new Set();
api.on('data:changed', (kinds) => {
  (Array.isArray(kinds) ? kinds : ['all']).forEach((k) => changeKinds.add(k));
  clearTimeout(changeTimer);
  changeTimer = setTimeout(applyChanges, 300);
});
async function applyChanges() {
  const k = changeKinds; changeKinds = new Set();
  const any = (...a) => k.has('all') || a.some((x) => k.has(x));
  await Promise.all([any('shows', 'feeds', 'sync') ? loadShows() : null, any('shows', 'feeds', 'sync') ? loadPrivateShows() : null, queueRefresh(),
    any('eps', 'sync') ? loadReminders() : null]); updateBadges();
  if (any('bookmarks', 'sync')) refreshEpMarks();
  const r = state.route && state.route.name;
  if (r === 'home') {
    if (any('shows', 'feeds', 'sync', 'eps')) { const top = main.scrollTop; await go(state.route, { replace: true, keepStage: true }); restoreScroll(top); }
    return;
  }
  if (state.viewRefresh) { try { await state.viewRefresh(any); } catch { /* the view was left */ } }
  await refreshLists();
}
// Scrolls back to 'top' once the rebuilt view is high enough (its parts load one after another)
function restoreScroll(top) {
  let n = 0;
  const step = () => { main.scrollTop = top; if (Math.abs(main.scrollTop - top) > 2 && ++n < 90) requestAnimationFrame(step); };
  step();
}
/* ================= Live broadcasts and support links ================= */
// Live broadcasts (Podcasting 2.0 <podcast:liveItem>, see live_items in db.rs): a show can announce a broadcast ('pending', with its
// start), run it ('live') and end it ('ended'). They are listed on the show page (section 'Live') and - while running - at the top of the
// start page; a notification tells when a subscribed show goes live (see notify_live in updater.rs). A running broadcast with a stream
// is played in the player like an episode, but without position, statistics, chapters or bookmarks (startEpisode with e.live); the
// remaining time shows 'LIVE'. A page to follow it elsewhere (<podcast:contentLink>) opens in the browser.
const liveStateText = (l) => {
  const st = l.state || l.status;
  if (st === 'live') return l.start_at ? t('live.since', { t: fmtDateTime(l.start_at) }) : t('live.badge');
  if (st === 'pending') return l.start_at ? t('live.at', { t: fmtDateTime(l.start_at) }) : t('live.soon');
  return l.start_at ? t('live.endedAt', { t: fmtDateTime(l.start_at) }) : t('live.ended');
};
// One broadcast: cover, state (a red dot while running), title, text; buttons 'Listen live' (running, with a stream) and 'Open page'.
// withShow = also the name of the show (start page).
function liveRow(l, show, withShow) {
  const st = l.state || l.status;
  const playing = () => state.ep && state.ep.live && state.ep.liveId === l.id && !media.paused;
  const playBtn = st === 'live' && l.url ? h('button', { class: 'btn sm', onclick: () => playLive(l, show) }) : null;
  const paint = () => { if (playBtn) playBtn.replaceChildren(ic(playing() ? 'pause' : 'play', 14), t(playing() ? 'ep.pause' : 'live.listen')); };
  paint();
  if (playBtn) { const on = () => { if (!playBtn.isConnected) { media.removeEventListener('play', on); media.removeEventListener('pause', on); return; } paint(); }; media.addEventListener('play', on); media.addEventListener('pause', on); }
  return h('div', { class: 'live-row ' + st },
    cover(l.image_url || show.image_url),
    h('div', { class: 'm' },
      h('div', { class: 'live-st' }, st === 'live' ? h('span', { class: 'live-dot', 'aria-hidden': 'true' }) : null, liveStateText(l)),
      h('div', { class: 't' }, l.title),
      withShow ? h('div', { class: 'a lnk', onclick: () => go({ name: 'show', id: show.id }) }, show.title) : null,
      l.snippet ? h('div', { class: 'd' }, l.snippet) : null,
      h('div', { class: 'btns' }, playBtn,
        l.link ? h('button', { class: 'btn sec sm', onclick: () => api.openExternal(l.link) }, ic('link', 14), t('live.open')) : null)));
}
// Plays a running broadcast (or pauses it, if it is the one playing)
function playLive(l, show) {
  if (state.ep && state.ep.live && state.ep.liveId === l.id) { togglePlay(); return; }
  startEpisode({ id: -l.id, live: true, liveId: l.id, title: l.title, show_id: show.id, show_title: show.title, image_url: l.image_url || null,
    show_image: show.image_url || null, audio_url: l.url, mime: l.mime, is_video: !!l.is_video, description: l.snippet || '', duration: 0, position: 0, played: 0 });
}
// 'Now playing' of a broadcast: cover, state, title, show, play button and the page link
function liveNowPlaying(e) {
  const playBtn = h('button', { class: 'btn', onclick: () => togglePlay() });
  const paint = () => playBtn.replaceChildren(ic(media.paused ? 'play' : 'pause', 16), t(media.paused ? 'live.listen' : 'ep.pause'));
  const on = () => { if (!playBtn.isConnected) { media.removeEventListener('play', on); media.removeEventListener('pause', on); return; } paint(); };
  paint(); media.addEventListener('play', on); media.addEventListener('pause', on);
  return h('div', { class: 'show-head np-head' }, cover(e.image_url || e.show_image),
    h('div', { style: 'flex:1;min-width:0' },
      h('div', { class: 'np-meta live-st' }, h('span', { class: 'live-dot', 'aria-hidden': 'true' }), t('live.badge')),
      h('h1', { class: 'np-h1' }, e.title),
      h('div', { class: 'au' }, h('span', { class: 'lnk', onclick: () => go({ name: 'show', id: e.show_id }) }, e.show_title)),
      h('div', { class: 'btns' }, playBtn),
      e.description ? h('div', { class: 'desc np-desc' }, e.description) : null));
}
// Support links of a show (Podcasting 2.0 <podcast:funding>, shows.funding): buttons 'Support' with the text of the podcaster (or the
// name of the site) below the people; they open in the browser. null if the show has none.
function fundingRow(s) {
  let list = [];
  try { list = JSON.parse(s.funding || '[]'); } catch { /* broken value: no links */ }
  if (!Array.isArray(list) || !list.length) return null;
  const host = (u) => { try { return new URL(u).hostname.replace(/^www\./, ''); } catch { return u; } };
  return h('div', { class: 'funding' }, h('span', { class: 'funding-l' }, ic('heart', 15), t('fund.title')),
    list.map((f) => h('button', { class: 'btn sec sm', title: f.url, onclick: () => api.openExternal(f.url) }, (f.text || '').trim() || host(f.url))));
}

/* ---- Place and license (since 3.5.1, Podcasting 2.0 <podcast:location> / <podcast:license>) ---- */
// A row under the information of a podcast or in the window of an episode: the place ('About: Austin, TX' or 'Made in: Studio') - a click
// opens a menu with the map (OpenStreetMap in the browser) and 'More from this place' -, and the license (opens its text if its address
// is known). null if there is neither. x = the podcast or episode with the columns place and license (JSON, '' = none).
const parseJ = (v) => { if (!v) return null; try { return JSON.parse(v); } catch { return null; } };
function placeUrl(p) {
  if (p.osm) return 'https://www.openstreetmap.org/' + ({ N: 'node', W: 'way', R: 'relation' }[p.osm[0]] || 'relation') + '/' + p.osm.slice(1);
  if (p.lat != null && p.lon != null) return `https://www.openstreetmap.org/?mlat=${p.lat}&mlon=${p.lon}#map=12/${p.lat}/${p.lon}`;
  return '';
}
/* ---- Reminders 'Listen later' (since 3.5.5, see reminders.rs) ---- */
// state.reminders: episode id -> time (ms) of its reminder, read again after changes of the episodes. When one is due the core sends
// 'reminder:due': a notification (Android: with a 'Play' button) and a bar in the window with 'Play', 'Later' (in an hour) and close.
async function loadReminders() {
  try { state.reminders = new Map((await api.remind.list()).map((r) => [r.id, r.at])); } catch { /* not available */ }
}
// The times offered in the menu: in an hour; this evening at 7 p.m. (until 5 p.m.); tomorrow morning at 8; Saturday at 9 (not on Fridays
// after 5 p.m. or at the weekend - then 'tomorrow' is nearly that); and a time of the user's own
function remindTimes(now = new Date()) {
  const at = (days, hr) => new Date(now.getFullYear(), now.getMonth(), now.getDate() + days, hr).getTime();
  const out = [['rem.hour', now.getTime() + 3600e3]];
  if (now.getHours() < 17) out.push(['rem.evening', at(0, 19)]);
  out.push(['rem.morning', at(1, 8)]);
  const toSat = (6 - now.getDay() + 7) % 7;
  if (toSat >= 2) out.push(['rem.weekend', at(toSat, 9)]);
  return out;
}
function remindPicker(e, x, y) {
  const fmt = (ms) => new Date(ms).toLocaleString(LOC, { weekday: 'short', hour: 'numeric', minute: '2-digit' });
  popup(x, y, [...remindTimes().map(([k, ms]) => ({ label: t(k) + ' · ' + fmt(ms), icon: 'clock', run: () => setReminder(e.id, ms) })),
    '-', { label: t('rem.custom'), icon: 'edit', run: () => remindCustom(e) }]);
}
// A time of the user's own: a small dialog with date and time (default: tomorrow at the same time)
function remindCustom(e) {
  closeOverlay();
  const pad = (n) => String(n).padStart(2, '0');
  const d = new Date(Date.now() + 864e5);
  const inp = h('input', { class: 'inp', type: 'datetime-local', value: `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}` });
  const ok = async () => {
    const ms = new Date(inp.value).getTime();
    if (!Number.isFinite(ms) || ms <= Date.now()) { toast(t('rem.past')); return; }
    closeOverlay(); await setReminder(e.id, ms);
  };
  const back = h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target === back) closeOverlay(); } },
    h('div', { class: 'sheet confirm', role: 'dialog' }, h('h2', null, t('rem.customTitle')), h('div', { class: 'sub', style: 'margin-bottom:10px' }, e.title), inp,
      h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: closeOverlay }, t('info.cancel')), h('button', { class: 'btn', onclick: ok }, t('rem.setOk')))));
  overlay.append(back);
  inp.focus();
}
async function setReminder(id, at) {
  try { await api.remind.set(id, at); } catch (err) { toast(errText(err)); return; }
  state.reminders.set(id, at); patchEpisode(id, {});
  toast(t('rem.set', { d: fmtDateTime(at) }));
}
async function clearReminder(id) {
  await api.remind.clear(id).catch(() => {});
  state.reminders.delete(id); patchEpisode(id, {});
  toast(t('rem.cleared'));
}
// Due reminders: one bar each (at most three) above the player bar, and the notification of the system
const remBars = h('div', { id: 'rem-bars', role: 'status' });
document.body.append(remBars);
api.on('reminder:due', async (list) => {
  for (const r of list) {
    state.reminders.delete(r.id);
    const shown = await api.remind.notify({ id: r.id, title: t('rem.notify'), body: `${r.show_title} – ${r.title}`, play: t('m.play'), channel: t('rem.channel') }).catch(() => false);
    if (!shown) notify(t('rem.notify'), `${r.show_title} – ${r.title}`, () => playEpisode(r.id));
    const bar = h('div', { class: 'rem-bar' }, ic('clock', 16),
      h('div', { class: 'grow' }, h('div', { class: 'rt' }, r.title), h('div', { class: 'rs' }, r.show_title)),
      h('button', { class: 'btn sm', onclick: () => { bar.remove(); playEpisode(r.id); } }, ic('play', 14), t('m.play')),
      h('button', { class: 'btn sec sm', title: t('rem.hour'), onclick: () => { bar.remove(); setReminder(r.id, Date.now() + 3600e3); } }, t('rem.later')),
      h('button', { class: 'icon-btn', title: t('set.close'), onclick: () => bar.remove(), html: icon('close', 14) }));
    remBars.append(bar);
    while (remBars.children.length > 3) remBars.firstChild.remove();
  }
  refreshLists();
});
// The list of the reminders at the top of 'Saved' (not while searching): time, episode, remove
function remindersSection() {
  const host = h('div');
  api.remind.list().then((list) => {
    if (!list.length || !host.isConnected) return;
    host.append(h('h2', { class: 'sec' }, t('rem.title')), h('div', { class: 'rem-list' }, list.map((r) => h('div', { class: 'rem-row' },
      h('span', { class: 'when' }, fmtDateTime(r.at)),
      h('button', { class: 'linklike grow', onclick: () => openEpisode(r.id) }, r.title, h('span', { class: 'rs' }, ' · ' + r.show_title)),
      h('button', { class: 'icon-btn', title: t('m.play'), 'aria-label': t('m.play'), onclick: () => playEpisode(r.id), html: icon('play', 14) }),
      h('button', { class: 'icon-btn', title: t('rem.remove'), 'aria-label': t('rem.remove'), onclick: async () => { await clearReminder(r.id); rerender(); }, html: icon('close', 14) })))));
  });
  return host;
}

// A hit of 'Appearances in other podcasts': its podcast (subscribed or as a preview), with the episode found in the search field
async function openElsewhere(r) {
  toast(t('disc.loadShow'));
  try { const id = await api.shows.preview(r.feedUrl); go({ name: 'show', id, q: r.title }); } catch (e) { toast(t('disc.feedErr', { e: errText(e) })); }
}

/* ---- Quick actions of the app icon and Siri (since 3.5.5, Android/iOS, see shortcuts.rs) ---- */
// 'Continue listening' plays the last episode on (else the first started one), 'Latest episodes' and 'Up Next' open those views
async function runShortcut(kind) {
  if (kind === 'latest') go({ name: 'latest' });
  else if (kind === 'queue') go({ name: 'nowplaying' });
  else if (kind === 'continue') {
    if (state.ep) { if (media.paused) togglePlay(); go({ name: 'nowplaying' }); return; }
    const secs = await api.home.sections({}).catch(() => []);
    const c = secs.find((s) => s.key === 'continue');
    if (c && c.items.length) await playEpisode(c.items[0].id); else go({ name: 'home' });
  }
}
// The labels in the language of the UI (after every change of the language)
function updateShortcuts() {
  if (!MOBILE) return;
  api.shortcuts({ items: [{ kind: 'continue', label: t('v.continue') }, { kind: 'latest', label: t('nav.latest') }, { kind: 'queue', label: t('nav.queue') }] }).catch(() => {});
}
// iOS: the places the user uses are offered to Siri (see Shortcuts.swift) - at most once a minute per place
const donated = {};
function donate(kind) {
  if (api.platform !== 'ios' || Date.now() - (donated[kind] || 0) < 60e3) return;
  donated[kind] = Date.now();
  api.donate(kind).catch(() => {});
}

/* ---- Release rhythm (since 3.5.5, see rhythm.rs) ---- */
// A line on the podcast page: how often it comes out (only if its episodes really follow a rhythm - otherwise 'irregular', and nothing at
// all with too few episodes) and when the next episode is expected; a resting podcast says since when, with the length of its earlier
// breaks between seasons (facts, no forecast). Not for local podcasts.
const wdName = (d) => new Date(2024, 0, 1 + d).toLocaleDateString(LOC, { weekday: 'long' }); // (1 January 2024 was a Monday)
const listFmt = (arr) => { try { return new Intl.ListFormat(LOC, { type: 'conjunction' }).format(arr); } catch { return arr.join(', '); } };
const hourText = (hr) => new Date(2024, 0, 1, hr).toLocaleTimeString(LOC, { hour: 'numeric', minute: '2-digit' });
// 'Today' / 'Tomorrow' / 'Wednesday, 1 April' (with the time if the podcast has a usual hour)
function rhythmWhen(ms, withTime) {
  const d = new Date(ms), now = new Date();
  const days = Math.round((new Date(d.getFullYear(), d.getMonth(), d.getDate()) - new Date(now.getFullYear(), now.getMonth(), now.getDate())) / 864e5);
  const day = Math.abs(days) <= 1 ? cap(rtf.format(days, 'day')) : d.toLocaleDateString(LOC, { weekday: 'long', day: 'numeric', month: 'long' });
  return withTime ? t('rh.at', { d: day, t: d.toLocaleTimeString(LOC, { hour: 'numeric', minute: '2-digit' }) }) : day;
}
// Length of a break: in weeks up to two months, else in months
const breakText = (days) => (days < 60 ? t('rh.weeks', { n: Math.max(1, Math.round(days / 7)) }) : t('rh.months', { n: Math.round(days / 30.44) }));
// The text of a rhythm (see rhythm::Rhythm), '' if there is nothing to say
// Since 3.5.6 with the schedule the feed declares (rhythm.source 'feed': marked 'according to the podcast'; its text beside the own
// analysis when that was kept), a finished podcast ('complete') and a declared plan that has ended ('ended', e.g. a season)
function rhythmText(r) {
  if (!r) return '';
  const declared = r.label && r.source !== 'feed' ? t('rh.declared', { l: r.label }) : '';
  if (r.state === 'complete') return [t('rh.complete'), r.last ? t('rh.last', { d: rhythmWhen(r.last, false) }) : ''].filter(Boolean).join(' · ');
  if (!r.kind || r.kind === 'unknown') return declared;
  if (r.kind === 'irregular') return [t('rh.irregular'), r.last ? t('rh.last', { d: rhythmWhen(r.last, false) }) : '', declared].filter(Boolean).join(' · ');
  const days = listFmt((r.days || []).map(wdName));
  const kind = { daily: t('rh.daily'), weekdays: t('rh.weekdays'), weekly: t('rh.weekly', { d: days }), biweekly: t('rh.biweekly', { d: days }),
    monthly: r.dom ? t('rh.monthlyDay', { n: r.dom }) : t('rh.monthly') }[r.kind] || '';
  const parts = [r.source === 'feed' ? t('rh.byFeed', { k: kind }) : kind];
  if (r.state === 'ended') {
    parts.push(t('rh.ended', { d: rhythmWhen(r.until, false) }));
    if (r.last) parts.push(t('rh.last', { d: rhythmWhen(r.last, false) }));
    return parts.join(' · ');
  }
  if (r.hour != null && r.state !== 'pause') parts.push(t('rh.hour', { t: hourText(r.hour) }));
  if ((r.breaks || []).length && r.state !== 'pause') parts.push(t('rh.seasons'));
  const withTime = r.hour != null;
  if (r.state === 'pause') {
    parts.push(t('rh.pause', { d: rhythmWhen(r.last, false) }));
    if ((r.breaks || []).length) parts.push(t('rh.breaks', { l: listFmt(r.breaks.map(breakText)) }));
  } else if (r.state === 'due') parts.push(t('rh.due', { d: rhythmWhen(r.next, withTime) }));
  else if (r.state === 'new_season' && r.next) parts.push(t('rh.newSeason', { d: rhythmWhen(r.next, withTime) }));
  else if (r.next) parts.push(t('rh.next', { d: rhythmWhen(r.next, withTime) }));
  if (declared) parts.push(declared);
  return parts.filter(Boolean).join(' · ');
}
function rhythmRow(s) {
  const host = h('div', { class: 'rhythm', title: t('rh.hint') });
  if (isLocalUrl(s.feed_url)) return host;
  api.shows.rhythm(s.id).then((r) => {
    const text = rhythmText(r);
    if (text && host.isConnected) host.replaceChildren(ic('clock', 14), h('span', null, text));
  }).catch(() => {});
  return host;
}
function metaRow(x) {
  const place = parseJ(x.place), lic = parseJ(x.license);
  if (!place && !lic) return null;
  const kids = [];
  if (place && place.name) {
    const label = t(place.rel === 'creator' ? 'geo.made' : 'geo.about', { p: place.name });
    kids.push(h('button', { class: 'btn sec sm meta-chip', 'aria-haspopup': 'menu', onclick: (ev) => {
      const r = ev.currentTarget.getBoundingClientRect(), url = placeUrl(place);
      popup(r.left, r.bottom + 4, [
        ...(url ? [{ label: t('geo.map'), icon: 'place', run: () => api.openExternal(url) }] : []),
        { label: t('geo.more'), icon: 'search', run: () => openPlace(place) }]);
    } }, ic('place', 14), label));
  }
  if (lic && lic.name) {
    const label = t('lic.label', { l: lic.name });
    kids.push(lic.url ? h('button', { class: 'btn sec sm meta-chip', title: lic.url, onclick: () => api.openExternal(lic.url) }, ic('license', 14), label)
      : h('span', { class: 'meta-chip plain' }, ic('license', 14), label));
  }
  return h('div', { class: 'meta-row' }, kids);
}
// 'More from this place': the subscribed podcasts and their episodes at the same place (same name or OpenStreetMap object)
async function openPlace(place) {
  const r = await api.shows.byPlace(place.name, place.osm || '');
  closeOverlay();
  const item = (img, title, sub, run) => h('button', { class: 'place-i', onclick: () => { closeOverlay(); run(); } }, cover(img), h('span', { class: 'place-t' }, h('b', null, title), sub ? h('small', null, sub) : null));
  const url = placeUrl(place);
  const sheet = h('div', { class: 'sheet place-sheet', role: 'dialog', 'aria-label': place.name },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
    h('h2', null, ic('place', 18), ' ', place.name),
    url ? h('button', { class: 'link-btn', onclick: () => api.openExternal(url) }, t('geo.map')) : null,
    r.shows.length ? h('div', null, h('h3', { class: 'set-h' }, t('nav.shows')), r.shows.map((s) => item(s.image_url, s.title, '', () => go({ name: 'show', id: s.id })))) : null,
    r.eps.length ? h('div', null, h('h3', { class: 'set-h' }, t('geo.eps')), r.eps.map((e) => item(e.image_url, e.title, e.show_title, () => openEpisode(e.id)))) : null,
    !r.shows.length && !r.eps.length ? h('div', { class: 'empty sm' }, t('geo.none')) : null);
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) closeOverlay(); } }, sheet));
}

/* ================= Chapters, transcript, people ================= */
// Chapters and transcripts come from the feed (Podcasting 2.0 / Podlove) or the ID3 tag of MP3 files and are loaded by the core
// when needed (see extras.rs). The player shows the current chapter after the podcast name and marks the chapters on the progress slider;
// the buttons 'Chapters' and 'Transcript' (enabled when the episode has them) open the side panel on the right. The panel shows the
// chapters / transcript of the playing episode, or of the episode whose details opened it; a click on a chapter or a transcript section
// plays from there. The transcript of the playing episode follows the playback (the current section is marked and scrolled into view -
// unless the user scrolled the transcript in the last 4 seconds) and can be searched (Enter jumps to the next hit).
// People: chips with picture, name and role on show pages and in the episode details; a click opens the view 'person'.
const xcache = new Map(); // episode id -> { extras, chapters, transcript } (promises, kept for the session)
const xOf = (id) => { let c = xcache.get(id); if (!c) { c = {}; xcache.set(id, c); } return c; };
const loadExtras = (id) => (xOf(id).extras ||= api.eps.extras(id).catch(() => null));
const loadChapters = (id) => (xOf(id).chapters ||= api.eps.chapters(id).catch(() => []));
const loadTranscript = (id) => (xOf(id).transcript ||= api.eps.transcript(id).catch(() => null));
el.chap = $('#p-chap'); el.trans = $('#p-trans');
setIcon(el.chap, 'chapters', 20); setIcon(el.trans, 'transcript', 20);
el.chap.disabled = el.trans.disabled = true;
state.chapters = [];
let chapIdx = -1;
// Index of the chapter at time t (-1 before the first one)
const chapterAt = (list, t) => { let i = -1; for (let k = 0; k < list.length; k++) { if (list[k].start <= t + 0.25) i = k; else break; } return i; };
// After a new episode was loaded: which extras it has, its chapters (for the player) and the panel
async function refreshExtras() {
  const e = state.ep;
  state.chapters = []; state.epMarks = []; chapIdx = -1; paintChapters();
  subsPrepare(e, false);
  if (e && !e.live) { markBtn.removeAttribute('disabled'); refreshEpMarks(); } else markBtn.setAttribute('disabled', '');
  el.chap.disabled = el.trans.disabled = true;
  if (!e || e.live) return;
  const x = await loadExtras(e.id);
  if (state.ep !== e || !x) return;
  el.trans.disabled = !x.transcript;
  subsPrepare(e, !!x.transcript);
  // (since 3.5.5 the chapters button is always usable: without chapters the panel offers to set own ones, see chapterTools)
  el.chap.disabled = false;
  if (x.chapters || x.maybeChapters) {
    const ch = await loadChapters(e.id);
    if (state.ep !== e) return;
    state.chapters = ch; paintChapters();
  }
  // an open panel follows the playing episode (unless it shows another episode the user chose)
  if (panel.open && panel.follow) { panel.epId = e.id; renderPanel(); }
}
// Chapter marks on the progress slider and the name of the current chapter in the player
function paintChapters() {
  const marks = $('#scrub-marks'); marks.replaceChildren();
  const d = Number.isFinite(media.duration) && media.duration > 0 ? media.duration : (state.ep && state.ep.duration) || 0;
  if (d) for (const c of state.chapters) if (c.start > 0 && c.start < d) marks.append(h('i', { style: `left:${(c.start / d) * 100}%` }));
  // (bookmarks of the playing episode: a mark of their own, in the accent color, see .bm in styles.css)
  if (d) for (const b of state.epMarks || []) if (b.at >= 0 && b.at <= d) marks.append(h('i', { class: 'bm', style: `left:${(b.at / d) * 100}%` }));
  paintChapterName();
}
function paintChapterName() {
  const c = state.chapters[chapIdx];
  $('#np-chap').textContent = c ? c.title || t('ch.n', { n: chapIdx + 1 }) : '';
  actAs($('#np-chap'), !!c);
}
media.addEventListener('durationchange', paintChapters);
media.addEventListener('timeupdate', () => {
  const i = chapterAt(state.chapters, media.currentTime);
  if (i !== chapIdx) { chapIdx = i; paintChapterName(); markChapters(); }
  if (liveTranscripts.size) followTranscripts();
});
$('#np-chap').onclick = () => { if (state.ep) openPanel('chapters', state.ep.id); };
el.chap.onclick = () => (panel.open && panel.tab === 'chapters' && state.ep && panel.epId === state.ep.id ? closePanel() : openPanel('chapters'));
el.trans.onclick = () => (panel.open && panel.tab === 'transcript' && state.ep && panel.epId === state.ep.id ? closePanel() : openPanel('transcript'));

/* ================= Bookmarks ================= */
// Marked places in episodes with an optional note (see bookmarks.rs). Set with the button with the flag in the player (asks for a note)
// or the key B (at once, without a note). They are listed in the view 'Bookmarks', in the side panel (tab 'Bookmarks') and in the
// details of an episode; the ones of the playing episode are marked on the progress slider. A click plays the episode from that place.
// The bookmarks of the playing episode (for the marks on the progress slider)
state.epMarks = [];
const markBtn = $('#p-mark');
setIcon(markBtn, 'flag', 20);
markBtn.setAttribute('disabled', '');
// Sets a bookmark at the current position of the playing episode; ask = ask for a note first
async function addBookmark(ask) {
  const e = state.ep; if (!e || e.live) return; // (no bookmarks in live broadcasts)
  const at = Math.max(0, media.currentTime || 0);
  let note = '';
  if (ask) { note = await askNote(t('bm.addAt', { t: fmtStamp(at) }), ''); if (note === null) return; }
  try { await api.bookmarks.add(e.id, at, note); toast(t('bm.added', { t: fmtStamp(at) })); } catch (err) { toast(errText(err)); }
}
markBtn.onclick = () => addBookmark(true);
// Small window for a note (several lines; Ctrl/Cmd+Enter or 'Save' saves). Resolves to the text ('' allowed) or null (cancelled).
function askNote(title, value, opts = {}) {
  return new Promise((resolve) => {
    const ta = h('textarea', { class: 'inp', rows: '4', maxlength: String(opts.max || 2000), placeholder: opts.ph || t('bm.notePh'), 'aria-label': title }); ta.value = value || '';
    let back;
    const done = (v) => { obs.disconnect(); back.remove(); resolve(v); };
    ta.addEventListener('keydown', (ev) => { if (ev.key === 'Enter' && (ev.ctrlKey || ev.metaKey)) done(ta.value.trim()); });
    back = h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target === back) done(null); } },
      h('div', { class: 'sheet confirm', role: 'dialog' }, h('h2', null, title), ta,
        h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: () => done(null) }, t('info.cancel')), h('button', { class: 'btn', onclick: () => done(ta.value.trim()) }, t('info.save')))));
    const obs = new MutationObserver(() => { if (!back.isConnected) { obs.disconnect(); resolve(null); } });
    overlay.append(back); obs.observe(overlay, { childList: true });
    ta.focus();
  });
}
// One bookmark: time, note (or a hint to add one), buttons to edit the note and to delete it; withEp = also cover, episode and podcast
// (view 'Bookmarks'). A click plays from the place.
function bookmarkRow(b, withEp) {
  const edit = async (ev) => {
    ev.stopPropagation();
    const note = await askNote(t('bm.editNote'), b.note); if (note === null) return;
    await api.bookmarks.note(b.id, note); b.note = note;
    row.replaceWith(bookmarkRow(b, withEp));
  };
  const del = async (ev) => {
    ev.stopPropagation();
    await api.bookmarks.remove(b.id); row.remove(); toast(t('bm.removed'));
  };
  const row = h('div', { class: 'bm-i', title: t('bm.playFrom', { t: fmtStamp(b.at) }), onclick: () => playAt(b.episode_id, b.at) },
    withEp ? h('span', { class: 'bm-art' }, coverImg(b.image_url || b.show_image)) : null,
    h('div', { class: 'bm-body' },
      withEp ? h('div', { class: 'bm-ep' }, b.ep_title) : null,
      withEp ? h('div', { class: 'bm-show' }, b.show_title) : null,
      h('div', { class: 'bm-note' + (b.note ? '' : ' empty') }, b.note || t('bm.noNote'))),
    h('span', { class: 'bm-time' }, fmtStamp(b.at)),
    h('button', { class: 'icon-btn', title: t('share.title'), html: icon('share', 15), onclick: (ev) => { ev.stopPropagation(); shareEpisode(b.episode_id, b.at); } }),
    h('button', { class: 'icon-btn', title: t('bm.editNote'), html: icon('edit', 15), onclick: edit }),
    h('button', { class: 'icon-btn', title: t('bm.remove'), html: icon('trash', 15), onclick: del }));
  return row;
}
// Tab 'Bookmarks' of the side panel: the bookmarks of the episode in the order of their place; for the playing episode a button sets one
function bookmarkPanel(bms, id) {
  const playing = state.ep && state.ep.id === id;
  return h('div', { class: 'bm-panel' },
    h('div', { class: 'bm-acts' }, playing ? h('button', { class: 'btn sec sm', onclick: () => addBookmark(true) }, ic('flag', 14), t('bm.add')) : null,
      bms.length ? h('button', { class: 'btn sec sm', onclick: () => exportNotes('ep', id) }, ic('note', 14), t('notes.exportEp')) : null),
    bms.length ? h('div', { class: 'bm-list' }, bms.map((b) => bookmarkRow(b, false))) : h('div', { class: 'empty sm' }, t('bm.noneEp')));
}
// Export of notes and bookmarks as Markdown (since 3.5.4, see notesexport.rs): kind 'ep' (one episode), 'show' (one podcast) or 'all'.
// The file holds the notes of the episodes, their bookmarks with links to the place and - where a transcript is on this device - the
// words spoken there. Saved in a file the user chooses (iOS: folder 'Notes' in the Files app).
async function exportNotes(kind, id) {
  try {
    const r = await api.notes.export(id, kind, t('notes.heading'));
    if (!r) return; // (cancelled)
    toast(r.n ? t('notes.saved', { n: r.n, f: r.name }) : t('notes.empty'));
  } catch (err) { toast(errText(err)); }
}
// Loads the bookmarks of the playing episode, marks them on the progress slider and redraws an open panel that shows them
async function refreshEpMarks() {
  const e = state.ep;
  state.epMarks = e ? await api.bookmarks.ofEp(e.id).catch(() => []) : [];
  if (state.ep !== e) return;
  paintChapters();
  if (panel.open && panel.tab === 'bookmarks') renderPanel();
}
// Plays an episode from the time 'sec' (the loaded one jumps there)
async function playAt(id, sec) {
  if (state.ep && state.ep.id === id) { media.currentTime = sec; if (media.paused) togglePlay(); return; }
  await playEpisode(id, { at: sec });
}
// 1:02:03 / 2:03
const fmtStamp = (sec) => { sec = Math.max(0, Math.floor(sec)); const hh = Math.floor(sec / 3600), mm = Math.floor((sec % 3600) / 60), ss = String(sec % 60).padStart(2, '0'); return hh ? `${hh}:${String(mm).padStart(2, '0')}:${ss}` : `${mm}:${ss}`; };

/* ---- Side panel ---- */
// panel.epId = shown episode, panel.tab = 'chapters' | 'transcript', panel.follow = follows the playing episode
const panelEl = $('#panel');
const panel = { open: false, tab: 'chapters', epId: null, follow: true };
function openPanel(tab, epId) {
  const playing = state.ep && state.ep.id;
  panel.open = true; panel.tab = tab; panel.epId = epId || playing; panel.follow = !epId || epId === playing;
  if (!panel.epId) return;
  document.body.classList.add('panel-open');
  renderPanel();
}
function closePanel() {
  panel.open = false; document.body.classList.remove('panel-open'); panelEl.replaceChildren();
  el.chap.classList.remove('on'); el.trans.classList.remove('on');
}
async function renderPanel() {
  const id = panel.epId;
  const [x, e] = await Promise.all([loadExtras(id), api.eps.get(id)]);
  if (!panel.open || panel.epId !== id) return;
  if (!x || !e) { closePanel(); return; }
  const bms = await api.bookmarks.ofEp(id).catch(() => []);
  if (!panel.open || panel.epId !== id) return;
  // (the tab 'Bookmarks' is there when the episode has bookmarks or is the one playing - then a bookmark can be set from it)
  // (chapters: also for the playing episode without any - own ones can be set there, see chapterTools)
  const tabs = [['chapters', 'p.chapters', x.chapters || x.maybeChapters || (state.ep && state.ep.id === id && !state.ep.live)], ['transcript', 'p.transcript', x.transcript],
    ['bookmarks', 'bm.title', bms.length || (state.ep && state.ep.id === id) || panel.tab === 'bookmarks']].filter((tb) => tb[2]);
  if (!tabs.some((tb) => tb[0] === panel.tab) && tabs.length) panel.tab = tabs[0][0];
  el.chap.classList.toggle('on', panel.tab === 'chapters'); el.trans.classList.toggle('on', panel.tab === 'transcript');
  const body = h('div', { class: 'pn-body' });
  panelEl.replaceChildren(
    h('div', { class: 'pn-head' },
      h('div', { class: 'tabs' }, tabs.map(([k, key]) => h('button', { class: panel.tab === k ? 'on' : '', onclick: () => { panel.tab = k; renderPanel(); } }, t(key)))),
      h('button', { class: 'icon-btn', title: t('set.close'), html: icon('close', 16), onclick: closePanel })),
    h('div', { class: 'pn-ep', title: e.title }, e.title),
    body);
  if (!tabs.length) { body.append(h('div', { class: 'empty sm' }, t('ch.none'))); return; }
  body.append(h('div', { class: 'empty sm' }, t('ch.loading')));
  if (panel.tab === 'bookmarks') {
    body.replaceChildren(bookmarkPanel(bms, id));
  } else if (panel.tab === 'chapters') {
    const chs = await loadChapters(id);
    if (!panel.open || panel.epId !== id || panel.tab !== 'chapters') return;
    body.replaceChildren(chs.length ? chapterList(chs, id, true) : h('div', { class: 'empty sm' }, t('ch.none')), chapterTools(chs, id));
    markChapters();
  } else {
    const tr = await loadTranscript(id);
    if (!panel.open || panel.epId !== id || panel.tab !== 'transcript') return;
    if (!tr || !tr.segments.length) { body.replaceChildren(h('div', { class: 'empty sm' }, t('tr.error'))); return; }
    body.replaceChildren(transcriptView(tr, id));
  }
}
// List of chapters of an episode (side panel and the view 'Now playing'): a click plays from there; the current one is marked
// (markChapters - every list of the playing episode)
// (a table of contents made from the transcript - entries with gen, see toc.rs - says so above the list)
// (edit = the side panel: own chapters - entries with own, see mychapters.rs - get buttons to rename and delete them)
function chapterList(chs, id, edit) {
  const own = edit && chs.length && chs[0].own;
  const list = h('div', { class: 'ch-list', 'data-ep': id }, chs.map((c, i) => h('div', { class: 'ch-i', 'data-i': i, onclick: () => playAt(id, c.start) },
    c.img ? h('span', { class: 'ch-img' }, coverImg(c.img)) : null,
    h('span', { class: 'ch-t' }, c.title || t('ch.n', { n: i + 1 })),
    c.url ? h('button', { class: 'icon-btn', title: t('ch.link'), html: icon('link', 14), onclick: (ev) => { ev.stopPropagation(); api.openExternal(c.url); } }) : null,
    own ? h('button', { class: 'icon-btn ch-edit', title: t('mych.rename'), 'aria-label': t('mych.rename'), html: icon('edit', 14), onclick: (ev) => { ev.stopPropagation(); renameOwnChapter(id, chs, i); } }) : null,
    own ? h('button', { class: 'icon-btn ch-del', title: t('mych.remove'), 'aria-label': t('mych.remove'), html: icon('close', 14), onclick: (ev) => { ev.stopPropagation(); saveOwnChapters(id, chs.filter((_, k) => k !== i)); } }) : null,
    h('span', { class: 'ch-time' }, fmtStamp(c.start)))));
  if (chs.length && chs[0].gen) return h('div', null, h('div', { class: 'toc-hint' }, ic('transcript', 14), h('span', null, t('toc.hint'))), list);
  if (own) return h('div', null, h('div', { class: 'toc-hint' }, ic('edit', 14), h('span', null, t('mych.hint'))), list);
  return list;
}

/* ---- Own chapters (since 3.5.5, see mychapters.rs) ---- */
// Below the chapters in the side panel: 'Set a chapter here' (the playing episode, at its current place; only where the podcast gives no
// chapters - none, own ones or a table of contents made from the transcript, whose sections then become the first own chapters) and the
// export of the shown chapters as a chapter file.
const ownable = (chs) => !chs.length || !!chs[0].gen || !!chs[0].own;
function chapterTools(chs, id) {
  const playing = state.ep && state.ep.id === id && !state.ep.live;
  const add = playing && ownable(chs) ? h('button', { class: 'btn sec sm', onclick: () => addOwnChapter(id) }, ic('plus', 14), t('mych.add')) : null;
  const exp = chs.length ? h('button', { class: 'btn sec sm', onclick: () => exportChapters(id) }, ic('download', 14), t('mych.export')) : null;
  return add || exp ? h('div', { class: 'ch-tools' }, add, exp) : '';
}
// Stores the own chapters of an episode (list of { start, title }; [] removes them) and shows them everywhere: cache, player, panel
async function saveOwnChapters(id, list) {
  try {
    const chs = await api.chapters.set(id, list.map((c) => [c.start, c.title || '']));
    // (no own ones left: the chapters of before - perhaps a table of contents - come back, so they are asked for again)
    xOf(id).chapters = chs.length ? Promise.resolve(chs) : null; xOf(id).extras = null;
    const now = chs.length ? chs : await loadChapters(id);
    if (state.ep && state.ep.id === id) { state.chapters = now; chapIdx = -1; paintChapters(); }
    if (panel.open && panel.epId === id) renderPanel();
    return now;
  } catch (err) { toast(errText(err)); return null; }
}
// A new chapter at the current place of the playing episode (named in a dialog; suggested: 'Chapter n')
async function addOwnChapter(id) {
  if (!state.ep || state.ep.id !== id || state.ep.live) return;
  const at = Math.max(0, Math.floor(media.currentTime || 0));
  const chs = await loadChapters(id);
  if (!ownable(chs)) { toast(t('mych.feed')); return; }
  const base = chs.map((c) => ({ start: c.start, title: c.title }));
  const pos = base.filter((c) => c.start < at).length;
  const title = await askName(t('mych.addAt', { t: fmtStamp(at) }), t('ch.n', { n: pos + 1 }), t('mych.addOk'));
  if (title == null) return;
  // (a chapter less than a second away from another one takes its place)
  const list = base.filter((c) => Math.abs(c.start - at) >= 1).concat([{ start: at, title }]).sort((a, b) => a.start - b.start);
  if (await saveOwnChapters(id, list)) toast(t('mych.added', { t: fmtStamp(at) }));
}
async function renameOwnChapter(id, chs, i) {
  const title = await askName(t('mych.rename'), chs[i].title || '', t('pl.save'));
  if (title == null) return;
  saveOwnChapters(id, chs.map((c, k) => ({ start: c.start, title: k === i ? title : c.title })));
}
async function exportChapters(id) {
  try {
    const r = await api.chapters.export(id);
    if (r && r.name) toast(t('mych.saved', { f: r.name }));
  } catch (err) { toast(errText(err)); }
}
/* ---- Soundbites (since 3.5.0) ---- */
// Short parts of an episode that the podcast picked (<podcast:soundbite>, see feedparse.rs): a list with title (or 'Soundbite at 1:13'),
// start and length, and a share button (link with the time). A click plays just that part: the playback stops by itself at its end
// (state.clip, see the timeupdate handler below) unless the user moves out of the part or loads another episode.
/* ---- Comments (since 3.5.1, Podcasting 2.0 <podcast:socialInteract>, see comments.rs) ---- */
// The comments of an episode, read-only. They are only loaded after a click ('Show comments'): reading them asks the server of the social
// network, which should not happen just by opening a window. A post on a Mastodon-style server (ActivityPub) is shown with its replies
// (indented by their depth in the thread, at most 4 steps); for other networks there is only the link. Replying happens in the browser.
// protocol = the protocol the feed names ('disabled' = switched off by the podcaster).
const hostOf = (u) => { try { return new URL(u).hostname.replace(/^www\./, ''); } catch { return ''; } };
function commentsBox(id, protocol) {
  const host = h('div', { class: 'cm' });
  if (protocol === 'disabled') { host.append(h('div', { class: 'empty sm' }, t('cm.off'))); return host; }
  const load = async (fresh) => {
    host.replaceChildren(h('div', { class: 'empty sm', role: 'status' }, t('ch.loading')));
    let r;
    try { r = await api.eps.comments(id, !!fresh); } catch { r = { protocol, error: 'x' }; }
    if (!host.isConnected) return;
    const open = r.url ? h('button', { class: 'btn sec sm', onclick: () => api.openExternal((r.root && r.root.url) || r.url) }, ic('link', 14), t('cm.open', { h: hostOf(r.url) })) : null;
    if (r.protocol === 'disabled') { host.replaceChildren(h('div', { class: 'empty sm' }, t('cm.off'))); return; }
    if (!r.root) {
      // (another network, or a post that could not be read: only the link)
      host.replaceChildren(h('div', { class: 'set-hint flat' }, t(r.protocol === 'activitypub' ? 'cm.failed' : 'cm.other')), h('div', { class: 'cm-act' }, open));
      return;
    }
    const list = r.comments || [];
    const when = (c) => (c.created ? h('time', { class: 'cm-time', datetime: c.created, title: fmtDateTime(Date.parse(c.created)) }, fmtDate(Date.parse(c.created))) : null);
    const one = (c) => h('article', { class: 'cm-i' + (c.depth ? '' : ' root'), style: `--d:${Math.min(4, c.depth)}`, 'aria-label': c.author.name },
      h('div', { class: 'cm-h' }, cover(c.author.avatar, 'cm-av'),
        h('span', { class: 'cm-who' }, h('b', null, c.author.name), h('small', null, '@' + c.author.acct)), when(c)),
      // (a content warning hides the text until it is opened, as in the social networks)
      c.spoiler ? h('details', { class: 'cm-cw' }, h('summary', null, c.spoiler), h('div', { class: 'cm-t rich' }, sanitize(c.html)))
        : h('div', { class: 'cm-t rich' }, sanitize(c.html)));
    host.replaceChildren(
      one(r.root),
      h('div', { class: 'cm-n' }, list.length ? t('cm.n', { n: list.length }) + (r.more ? ' +' : '') : t('cm.none')),
      ...list.map(one),
      h('div', { class: 'cm-act' }, open, h('button', { class: 'btn sec sm', onclick: () => load(true) }, ic('refresh', 14), t('cm.reload'))),
      h('div', { class: 'set-hint flat' }, t('cm.reply')));
  };
  host.append(h('button', { class: 'btn sec sm cm-show', onclick: () => load(false) }, ic('comment', 14), t('cm.show')));
  return host;
}

function soundbiteList(bites, id) {
  // (a row: a real button that plays the part - its visible text is its name for screen readers - and the share button beside it)
  return h('div', { class: 'ch-list sb-list', 'data-ep': id }, bites.map((b) => h('div', { class: 'ch-i sb-i' },
    h('button', { class: 'sb-play', title: t('sb.play', { t: b.title || t('sb.at', { t: fmtStamp(b.start) }) }), onclick: () => playClip(id, b) },
      h('span', { class: 'sb-ic' }, ic('play', 12)),
      h('span', { class: 'ch-t' }, b.title || t('sb.at', { t: fmtStamp(b.start) })),
      h('span', { class: 'ch-time' }, fmtStamp(b.start) + ' · ' + t('sb.len', { n: Math.round(b.dur) }))),
    h('button', { class: 'icon-btn', title: t('sb.share'), 'aria-label': t('sb.share'), html: icon('share', 14), onclick: () => shareEpisode(id, b.start) }))));
}
/* ---- 'Ends at' and the listening time planner (since 3.5.2, see planner.rs) ---- */
// '2 h 5 min left · ends at 21:45' (tomorrow: with the weekday); unknown = episodes without a known length (not counted)
function endsAtText(secs, unknown) {
  const end = new Date(Date.now() + secs * 1000), now = new Date();
  const time = end.toLocaleTimeString(LOC, { hour: '2-digit', minute: '2-digit' });
  const day = end.toDateString() === now.toDateString() ? time : end.toLocaleDateString(LOC, { weekday: 'short' }) + ' ' + time;
  return t('end.left', { d: fmtMin(secs) }) + ' · ' + t('end.at', { t: day }) + (unknown ? ' · ' + t('end.unknown', { n: unknown }) : '');
}
// The window 'Plan listening time': a time span, the playback speed (the current one), a group of podcasts and an order; the episodes
// that fill it are shown at once and can be added to 'Up next' (at the end) or replace it.
let planPrefs = { mins: 45, group: '', order: 'new' };
async function openPlanner() {
  closeOverlay();
  const groups = await api.groups.list().catch(() => []);
  const speed = media.playbackRate || 1;
  const sel = (value, options, onchange, label) => h('select', { class: 'sel', 'aria-label': label, onchange: (ev) => onchange(ev.target.value) },
    options.map(([v, l]) => h('option', { value: v, ...(String(v) === String(value) ? { selected: '' } : {}) }, l)));
  const list = h('div', { class: 'plan-list' }), sum = h('div', { class: 'plan-sum', role: 'status' });
  let plan = { eps: [] }, asked = 0;
  const addBtn = h('button', { class: 'btn', onclick: () => apply(false) }, ic('queue', 16), t('plan.add'));
  const replBtn = h('button', { class: 'btn sec', onclick: () => apply(true) }, t('plan.replace'));
  // (options changed quickly one after the other: only the answer to the last question is shown - an older one may come later)
  const paint = async () => {
    const n = ++asked;
    const p = await api.queue.plan(planPrefs.mins, speed, planPrefs.group, planPrefs.order, state.ep && !state.ep.live ? state.ep.id : 0);
    if (n !== asked) return;
    plan = p;
    sum.textContent = plan.eps.length ? t('plan.sum', { n: plan.eps.length, d: fmtMin(plan.secs), m: planPrefs.mins }) : t('plan.none');
    list.replaceChildren(...plan.eps.map((e) => h('div', { class: 'plan-i' }, cover(e.image_url), h('span', { class: 'place-t' }, h('b', null, e.title), h('small', null, e.show_title)),
      h('span', { class: 'plan-d' }, fmtMin(e.rest)))));
    addBtn.disabled = replBtn.disabled = !plan.eps.length;
  };
  const apply = async (replace) => {
    if (replace) await api.queue.clear();
    for (const e of plan.eps) { await api.queue.add(e.id, false); state.queueIds.add(e.id); }
    toast(t('plan.added', { n: plan.eps.length }));
    closeOverlay();
  };
  const mins = [15, 20, 30, 45, 60, 90, 120, 180];
  const sheet = h('div', { class: 'sheet plan-sheet', role: 'dialog', 'aria-label': t('plan.title') },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
    h('h2', null, t('plan.title')), h('div', { class: 'set-hint flat' }, t('plan.hint', { s: speed.toLocaleString(LOC) + '×' })),
    h('div', { class: 'plan-opts' },
      sel(planPrefs.mins, mins.map((m) => [m, fmtMin(m * 60)]), (v) => { planPrefs.mins = +v; paint(); }, t('plan.time')),
      sel(planPrefs.group, [['', t('plan.allShows')], ...groups.map((g) => [g.name, g.name])], (v) => { planPrefs.group = v; paint(); }, t('plan.group')),
      sel(planPrefs.order, [['new', t('plan.new')], ['old', t('plan.old')], ['short', t('plan.short')]], (v) => { planPrefs.order = v; paint(); }, t('plan.order'))),
    sum, list,
    h('div', { class: 'btns end' }, replBtn, addBtn));
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) closeOverlay(); } }, sheet));
  if (!mins.includes(planPrefs.mins)) planPrefs.mins = 45;
  await paint();
}

/* ---- Own clips (since 3.5.2, see clips.rs) ---- */
// A window to mark a part of an episode - start and end as times ('1:23', '1:02:03' or seconds), each can be set to the current position
// of the player - listen to it (as a soundbite: the playback stops at its end) and save it as an audio file. MP3 episodes are cut without
// loss; other formats become WAV files (desktop only). At most 10 minutes.
const CLIP_MAX = 600;
// '1:02:03' / '12:34' / '75' -> seconds (NaN for anything else)
function parseStamp(s) {
  const p = String(s).trim().replace(',', '.').split(':');
  if (!p.length || p.length > 3 || p.some((x) => !/^\d+(\.\d+)?$/.test(x))) return NaN;
  return p.reduce((a, x) => a * 60 + Number(x), 0);
}
function openClip(e) {
  closeOverlay();
  const here = () => (state.ep && state.ep.id === e.id ? media.currentTime : null);
  const s0 = Math.floor(here() ?? 0);
  const field = (v, label) => h('input', { class: 'inp clip-t', value: fmtStamp(v), inputmode: 'numeric', 'aria-label': label, oninput: check });
  const startIn = field(s0, t('clip.start')), endIn = field(s0 + 30, t('clip.end'));
  const info = h('div', { class: 'clip-info', role: 'status' });
  const listen = h('button', { class: 'btn sec', onclick: () => { const r = check(); if (r) playClip(e.id, { start: r[0], dur: r[1] - r[0] }); } }, ic('play', 16), t('clip.listen'));
  const save = h('button', { class: 'btn', onclick: async () => {
    const r = check();
    if (!r) return;
    save.disabled = true; info.textContent = t('clip.making');
    let res;
    try { res = await api.clips.export(e.id, r[0], r[1]); } catch { res = { error: 'format' }; }
    save.disabled = false; check();
    if (!res) return; // dialog cancelled
    if (res.error) { info.textContent = t('clip.err.' + res.error); info.classList.add('bad'); return; }
    toast(t('clip.saved', { n: res.name }));
    closeOverlay();
  } }, ic('download', 16), t('clip.save'));
  // checks both times; returns [start, end] or null (and says why)
  function check() {
    const a = parseStamp(startIn.value), b = parseStamp(endIn.value);
    let err = '';
    if (isNaN(a) || isNaN(b)) err = t('clip.badTime');
    else if (b <= a) err = t('clip.order');
    else if (b - a > CLIP_MAX) err = t('clip.tooLong', { n: CLIP_MAX / 60 });
    else if (e.duration && a >= e.duration) err = t('clip.after');
    info.classList.toggle('bad', !!err);
    info.textContent = err || t('clip.len', { t: fmtStamp(b - a) });
    listen.disabled = save.disabled = !!err;
    return err ? null : [a, b];
  }
  const nowBtn = (inp) => h('button', { class: 'btn sec sm', onclick: () => { const p = here(); if (p == null) { toast(t('clip.notPlaying')); return; } inp.value = fmtStamp(p); check(); } }, t('clip.now'));
  const sheet = h('div', { class: 'sheet clip-sheet', role: 'dialog', 'aria-label': t('clip.title') },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
    h('h2', null, t('clip.title')), h('div', { class: 'clip-ep' }, e.title),
    h('div', { class: 'clip-grid' },
      h('span', null, t('clip.start')), startIn, nowBtn(startIn),
      h('span', null, t('clip.end')), endIn, nowBtn(endIn)),
    info,
    h('div', { class: 'set-hint flat' }, t(MOBILE ? 'clip.hintMobile' : 'clip.hint')),
    h('div', { class: 'btns end' }, listen, save));
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) closeOverlay(); } }, sheet));
  check();
  startIn.focus();
}

/* ================= Subtitles and read-along (since 3.5.6) ================= */
// Both are made from the timed transcript of the playing episode. Its sections (see transcript.rs: up to about 30 seconds) are split by
// cuesOf into lines of at most SUB_MAX characters - at the end of a sentence, else after a comma, else between words - and each line gets
// a share of its section's time by its length (the transcript sent to the UI has no times of single words).
//  - Subtitles: over the video (#stage-sub). The button 'Subtitles' in the title bar of the video switches them (kept per device in the
//    browser storage, 'subsOn'); it is usable when the episode has a transcript (an untimed one gives a notice). Place: setting subPos.
//  - Read-along: a view over the whole window with the current line large and two lines before and three after it smaller, for audio
//    episodes above all; a click on a line plays from there; play/pause and back below; Escape or the close button ends it. Opened with
//    the button in the bar of the transcript or a keyboard shortcut (keys.a.readAlong). It follows a change of the episode.
// Size of both: setting subSize (s, m, l, xl; CSS variable --subk, also changed with A− / A+ in the read-along view).
const SUB_MAX = 84, SUB_SIZES = ['s', 'm', 'l', 'xl'], SUB_K = { s: 0.8, m: 1, l: 1.3, xl: 1.7 };
const cueCache = new WeakMap(); // transcript -> lines
// Splits the text of a section into lines (see above)
function splitLine(text) {
  const out = []; let rest = String(text || '').replace(/\s+/g, ' ').trim();
  while (rest.length > SUB_MAX) {
    const head = rest.slice(0, SUB_MAX + 1);
    let cut = -1;
    // (the last end of a sentence / comma / space in the line, but not in its first third - else the line would be very short)
    for (const re of [/[.!?…]["»”]?(?=\s)/g, /[,;:–—](?=\s)/g, /\s/g]) {
      for (let m; (m = re.exec(head));) if (m.index >= SUB_MAX * 0.35) cut = m.index + m[0].trim().length;
      if (cut > 0) break;
    }
    if (cut <= 0) cut = SUB_MAX;
    out.push(rest.slice(0, cut).trim()); rest = rest.slice(cut).trim();
  }
  if (rest) out.push(rest);
  return out;
}
// The lines of a timed transcript [{ start, end, text, speaker }] (cached per transcript)
function cuesOf(tr) {
  if (!tr || !tr.timed) return [];
  let cues = cueCache.get(tr);
  if (cues) return cues;
  cues = [];
  const segs = tr.segments.filter((s) => s.start != null && s.text);
  segs.forEach((sg, i) => {
    const next = segs[i + 1];
    // (the end: that of the section, else the start of the next one, else a reading time by the length)
    let end = sg.end != null && sg.end > sg.start ? sg.end : next ? next.start : sg.start + Math.max(3, sg.text.length / 15);
    if (next && end > next.start) end = Math.max(sg.start + 0.5, next.start);
    const parts = splitLine(sg.text), total = parts.reduce((n, p) => n + p.length, 0) || 1;
    let at = sg.start;
    for (const p of parts) { const d = ((end - sg.start) * p.length) / total; cues.push({ start: at, end: at + d, text: p, speaker: sg.speaker || '' }); at += d; }
  });
  cueCache.set(tr, cues);
  return cues;
}
// Index of the line at time tm (-1 before the first one)
function cueAt(cues, tm) {
  let lo = 0, hi = cues.length - 1, i = -1;
  while (lo <= hi) { const mid = (lo + hi) >> 1; if (cues[mid].start <= tm + 0.1) { i = mid; lo = mid + 1; } else hi = mid - 1; }
  return i;
}
const subs = { on: (() => { try { return localStorage.getItem('subsOn') === '1'; } catch { return false; } })(), id: 0, has: false, cues: null, idx: -2 };
const subBox = $('#stage-sub'), ccBtn = $('#stage-cc');
setIcon('#stage-cc', 'cc', 16);
// Size and place of the subtitles and the read-along view from the settings
function subsStyle() {
  document.documentElement.style.setProperty('--subk', String(SUB_K[SET.subSize] || 1));
  subBox.classList.toggle('top', SET.subPos === 'top');
}
// A new episode (has = it has a transcript): the button, the lines (loaded when the subtitles or the read-along view need them)
function subsPrepare(e, has) {
  const id = e && !e.live ? e.id : 0;
  if (id !== subs.id) { subs.id = id; subs.cues = null; subs.idx = -2; }
  subs.has = !!id && has;
  ccBtn.disabled = !subs.has;
  ccBtn.classList.toggle('on', subs.on && subs.has); ccBtn.setAttribute('aria-pressed', String(subs.on && subs.has));
  if (subs.has && (subs.on || ra)) subsLoad().then(() => { subsPaint(); if (ra && ra.id !== subs.id) openReadAlong(); });
  else { subsPaint(); if (ra && ra.id !== id && !has && id) closeReadAlong(); }
}
// Loads the lines of the playing episode (none: an empty list)
async function subsLoad() {
  const id = subs.id;
  if (!id || subs.cues) return subs.cues || [];
  const tr = await loadTranscript(id);
  if (subs.id === id) subs.cues = cuesOf(tr);
  return subs.cues || [];
}
// Shows the line at the current time (subtitles and read-along view)
function subsPaint() {
  const cues = subs.cues || [], i = cueAt(cues, media.currentTime), cue = cues[i];
  // (after the end of a line nothing is shown until the next one - pauses in the speech stay empty)
  const show = subs.on && subs.has && cue && media.currentTime <= cue.end + 0.6 ? cue.text : '';
  if (subBox.textContent !== show) subBox.textContent = show;
  subBox.classList.toggle('hidden', !show);
  if (ra && ra.id === subs.id && i !== ra.idx) paintReadAlong(i);
}
['timeupdate', 'seeked'].forEach((ev) => media.addEventListener(ev, () => { if ((subs.on && subs.has) || ra) subsPaint(); }));
// The button in the title bar of the video
function toggleSubs() {
  if (!subs.has) { toast(t('ra.none')); return; }
  subs.on = !subs.on;
  try { localStorage.setItem('subsOn', subs.on ? '1' : '0'); } catch {}
  ccBtn.classList.toggle('on', subs.on); ccBtn.setAttribute('aria-pressed', String(subs.on));
  if (subs.on) subsLoad().then((cues) => { if (!cues.length) toast(t('ra.none')); subsPaint(); });
  else subsPaint();
}
ccBtn.onclick = toggleSubs;
// Read-along view (see above); ra = { id, view, lines, idx } while it is open
let ra = null;
async function openReadAlong() {
  const e = state.ep;
  if (!e || e.live) { toast(t('ra.none')); return; }
  const id = e.id;
  if (subs.id !== id) subsPrepare(e, true);
  const cues = await subsLoad();
  if (!state.ep || state.ep.id !== id) return;
  if (!cues.length) { toast(t('ra.none')); closeReadAlong(); return; }
  const back = ra ? null : document.activeElement;
  closeReadAlong(true);
  const lines = h('div', { class: 'ra-lines' });
  const playBtn = h('button', { class: 'ra-play', 'aria-label': t('p.play'), onclick: () => togglePlay() });
  const paintPlay = () => { playBtn.innerHTML = icon(media.paused ? 'play' : 'pause', 30); playBtn.setAttribute('aria-pressed', String(!media.paused)); };
  const size = (d) => { const k = SUB_SIZES[Math.max(0, Math.min(SUB_SIZES.length - 1, SUB_SIZES.indexOf(SET.subSize || 'm') + d))]; saveSetting({ subSize: k }).then(subsStyle); };
  const view = h('div', { class: 'readalong', role: 'dialog', 'aria-modal': 'true', 'aria-label': t('ra.title') },
    // (A− / A+: the names begin with the visible text - WCAG 2.5.3 'label in name')
    h('div', { class: 'ra-head' },
      h('div', { class: 'ra-t' }, h('b', null, e.title), h('span', null, e.show_title || '')),
      h('button', { class: 'icon-btn', title: t('ra.smaller'), 'aria-label': 'A− ' + t('ra.smaller'), onclick: () => size(-1) }, 'A−'),
      h('button', { class: 'icon-btn ra-big', title: t('ra.larger'), 'aria-label': 'A+ ' + t('ra.larger'), onclick: () => size(1) }, 'A+'),
      h('button', { class: 'icon-btn', title: t('set.close'), 'aria-label': t('set.close'), html: icon('close', 20), onclick: () => closeReadAlong() })),
    lines,
    h('div', { class: 'ra-foot' },
      // (back by the configured seconds: the same icon and name as in the player, the number is part of the name - WCAG 2.5.3)
      h('button', { class: 'icon-btn', title: t('p.back', { n: SET.skipBack }), html: skipSvg(true, SET.skipBack), onclick: () => seekBy(-SET.skipBack) }), playBtn));
  ra = { id, view, lines, idx: -2, back, paintPlay };
  paintPlay();
  document.body.append(view);
  paintReadAlong(cueAt(cues, media.currentTime));
  playBtn.focus();
}
// The lines around line i: two before, the current one, three after (the current one large; a click plays from a line)
function paintReadAlong(i) {
  if (!ra) return;
  ra.idx = i;
  const cues = subs.cues || [], from = Math.max(0, i - 2), to = Math.min(cues.length, Math.max(i, 0) + 4);
  const rows = [];
  for (let k = from; k < to; k++) {
    const c = cues[k];
    rows.push(h('button', { class: 'ra-line' + (k === i ? ' cur' : k < i ? ' past' : ''), ...(k === i ? { 'aria-current': 'true' } : {}),
      onclick: () => { media.currentTime = c.start; if (media.paused) togglePlay(); } },
      c.speaker && (k === from || cues[k - 1].speaker !== c.speaker) ? h('span', { class: 'ra-sp' }, c.speaker) : null, c.text));
  }
  // (before the first line: where the transcript begins)
  if (i < 0 && cues.length) rows.unshift(h('div', { class: 'ra-wait' }, t('ra.starts', { t: fmtStamp(cues[0].start) })));
  ra.lines.replaceChildren(...rows);
}
function closeReadAlong(quiet) {
  if (!ra) return;
  const { view, back } = ra;
  ra = null; view.remove();
  if (!quiet && back && back.isConnected) back.focus();
}
['play', 'pause'].forEach((ev) => media.addEventListener(ev, () => { if (ra) ra.paintPlay(); }));
document.addEventListener('keydown', (ev) => { if (ra && ev.key === 'Escape') { ev.stopPropagation(); closeReadAlong(); } }, true);

async function playClip(id, b) {
  await playAt(id, b.start);
  if (state.ep && state.ep.id === id) state.clip = { id, start: b.start, end: b.start + b.dur };
}
media.addEventListener('timeupdate', () => {
  const c = state.clip;
  if (!c) return;
  const now = media.currentTime;
  // (another episode, or the user moved out of the part: the playback goes on normally)
  if (!state.ep || state.ep.id !== c.id || now < c.start - 1.5 || now > c.end + 3) { state.clip = null; return; }
  if (now >= c.end) { state.clip = null; media.pause(); }
});
function markChapters() {
  const id = state.ep && state.ep.id;
  document.querySelectorAll('.ch-list').forEach((l) => l.querySelectorAll('.ch-i').forEach((r) => r.classList.toggle('on', Number(l.dataset.ep) === id && Number(r.dataset.i) === chapIdx)));
}
// Transcript (side panel and the view 'Now playing'): search field with the number of hits, then the sections (speaker when it changes,
// time, text) in a box of its own. Each transcript keeps its own state; the ones of the playing episode follow the playback (followTranscripts:
// the current section is marked and scrolled to the middle of the box - only the box scrolls, not the page - unless the user scrolled the
// transcript in the last 4 seconds).
const liveTranscripts = new Set();
function transcriptView(tr, id) {
  const w = { tr, id, segs: [], idx: -1, userScroll: 0, hits: [], hit: -1 };
  const count = h('span', { class: 'tr-count' });
  const input = h('input', { class: 'inp tr-search', type: 'search', placeholder: t('tr.search'), spellcheck: 'false' });
  const list = h('div', { class: 'tr-list' });
  // scrolls the box so that the element is in its middle
  const center = (node, smooth) => {
    const top = node.getBoundingClientRect().top - list.getBoundingClientRect().top + list.scrollTop;
    list.scrollTo({ top: Math.max(0, top - list.clientHeight / 2 + node.offsetHeight / 2), behavior: smooth ? scrollMode() : 'auto' });
  };
  let lastSpeaker = null;
  w.segs = tr.segments.map((sg, i) => {
    const text = h('span', { class: 'tr-x' }, sg.text);
    // (a click plays from there - not when it ended a selection of text, see the quote button below; right click: share the section)
    const row = h('div', { class: 'tr-seg' + (tr.timed ? ' timed' : ''), 'data-i': i, onclick: () => { if (tr.timed && !selectedQuote(list)) playAt(id, sg.start); },
      oncontextmenu: (ev) => { ev.preventDefault(); const q = selectedQuote(list);
        popup(ev.clientX, ev.clientY, [{ label: t('quote.share'), icon: 'share', run: () => (q ? shareQuote(id, q.text, q.at, q.speaker) : shareQuote(id, sg.text, sg.start, sg.speaker)) }]); } },
      sg.speaker && sg.speaker !== lastSpeaker ? h('div', { class: 'tr-sp' }, sg.speaker) : null,
      tr.timed ? h('span', { class: 'tr-time' }, fmtStamp(sg.start)) : null, text);
    lastSpeaker = sg.speaker || lastSpeaker;
    list.append(row);
    return { row, text, sg };
  });
  // Search: marks the hits (as text nodes, never as HTML) and counts them; Enter goes to the next hit, Shift+Enter back
  let st2;
  // (matched case-insensitively on the original text - lower-casing first can change the length of a text, e.g. 'İ', and the marks
  // would then be shifted)
  const search = () => {
    const q = input.value.trim();
    const re = q ? new RegExp(q.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'giu') : null;
    w.hits = []; w.hit = -1;
    for (const sgm of w.segs) {
      const txt = sgm.sg.text;
      if (!q) { sgm.text.textContent = txt; continue; }
      let pos = 0, m;
      const parts = [];
      re.lastIndex = 0;
      while ((m = re.exec(txt))) { parts.push(txt.slice(pos, m.index), h('mark', null, m[0])); pos = m.index + m[0].length; }
      if (parts.length) { parts.push(txt.slice(pos)); sgm.text.replaceChildren(...parts); w.hits.push(...sgm.text.querySelectorAll('mark')); }
      else sgm.text.textContent = txt;
    }
    count.textContent = q ? (w.hits.length ? t('tr.hits', { n: w.hits.length }) : t('tr.noHits')) : '';
  };
  input.addEventListener('input', () => { clearTimeout(st2); st2 = setTimeout(search, 150); });
  input.addEventListener('keydown', (ev) => {
    if (ev.key !== 'Enter') return;
    clearTimeout(st2); if (!w.hits.length) search();
    if (!w.hits.length) return;
    if (w.hit >= 0) w.hits[w.hit].classList.remove('cur');
    w.hit = (w.hit + (ev.shiftKey ? -1 : 1) + w.hits.length) % w.hits.length;
    const m = w.hits[w.hit]; m.classList.add('cur'); center(m.closest('.tr-seg'), false);
    w.userScroll = performance.now();
    count.textContent = t('tr.hitOf', { i: w.hit + 1, n: w.hits.length });
  });
  // Quotes (since 3.5.4): when text of the transcript is selected, a button 'Share quote' appears above the list
  const qBtn = h('button', { class: 'btn sm tr-qbtn', hidden: '', onmousedown: (ev) => ev.preventDefault(), onclick: () => {
    const q = selectedQuote(list); if (q) shareQuote(id, q.text, q.at, q.speaker);
  } }, ic('share', 14), t('quote.share'));
  const onSel = () => { if (!list.isConnected) { document.removeEventListener('selectionchange', onSel); return; } qBtn.hidden = !selectedQuote(list); };
  document.addEventListener('selectionchange', onSel);
  w.qBtn = qBtn;
  // manual scrolling pauses following the playback for 4 seconds
  for (const ev of ['wheel', 'touchmove', 'keydown']) list.addEventListener(ev, () => { w.userScroll = performance.now(); }, { passive: true });
  // Marks the section that is playing and keeps it in view
  w.follow = (jump) => {
    if (!tr.timed || !w.segs.length) return;
    const tm = media.currentTime;
    let i = w.idx;
    if (i < 0 || i >= w.segs.length || w.segs[i].sg.start > tm || (w.segs[i + 1] && w.segs[i + 1].sg.start <= tm)) {
      let lo = 0, hi = w.segs.length - 1; i = -1;
      while (lo <= hi) { const mid = (lo + hi) >> 1; if (w.segs[mid].sg.start <= tm + 0.2) { i = mid; lo = mid + 1; } else hi = mid - 1; }
    }
    if (i === w.idx && !jump) return;
    if (w.idx >= 0 && w.segs[w.idx]) w.segs[w.idx].row.classList.remove('on');
    w.idx = i;
    if (i < 0) return;
    const row = w.segs[i].row; row.classList.add('on');
    if (performance.now() - w.userScroll > 4000) center(row, !jump);
  };
  // (since 3.5.6: the read-along view of the playing episode, see 'Subtitles and read-along')
  const raBtn = tr.timed ? h('button', { class: 'icon-btn tr-ra', title: t('ra.open'), 'aria-label': t('ra.open'), html: icon('readalong', 18),
    onclick: async () => { if (!state.ep || state.ep.id !== id) await playAt(id, 0); openReadAlong(); } }) : null;
  // notes: text without times; errors of the file that were corrected automatically (see transcript.rs)
  w.el = h('div', { class: 'tr-wrap' }, ...[h('div', { class: 'tr-bar' }, input, count, qBtn, raBtn), tr.timed ? null : h('div', { class: 'tr-note' }, t('tr.untimed')),
    tr.repaired ? h('div', { class: 'tr-note' }, t('tr.repaired')) : null, localTrNote(tr, id), list].filter(Boolean));
  liveTranscripts.add(w);
  // (after it is on screen: jump to the current section)
  requestAnimationFrame(() => { if (state.ep && state.ep.id === id) w.follow(true); });
  return w.el;
}
// The transcripts of the playing episode follow the playback (transcripts no longer on screen are forgotten)
function followTranscripts() {
  for (const w of liveTranscripts) {
    if (!w.el.isConnected) { liveTranscripts.delete(w); continue; }
    if (state.ep && w.id === state.ep.id) w.follow();
  }
}

/* ---- Quotes from transcripts (since 3.5.4) ---- */
// Selected text in a transcript (or a section by right click, or the section playing with the shortcut 'quote') can be shared as a quote:
// as text - the quote in the quotation marks of the UI language, who said it, episode, podcast and time, and a link that plays from
// there - and as a picture (1080 x 1080 pixels: the quote on the colors of the app, with cover, episode, podcast and time), drawn on a
// canvas in the UI and saved through the core (quote:saveImage). Quotes are cut at QUOTE_MAX characters.
const QUOTE_MAX = 500;
// The quote selected in the list of a transcript: { text, at (start of its first section), speaker } or null
function selectedQuote(list) {
  const sel = window.getSelection && window.getSelection();
  if (!sel || sel.isCollapsed || !sel.rangeCount) return null;
  const text = sel.toString().replace(/\s+/g, ' ').trim();
  const r = sel.getRangeAt(0);
  if (!text || !list.contains(r.commonAncestorContainer)) return null;
  const node = r.startContainer.nodeType === 1 ? r.startContainer : r.startContainer.parentElement;
  const row = node && node.closest('.tr-seg');
  const w = [...liveTranscripts].find((x) => x.el.contains(list));
  const sg = row && w ? w.segs[+row.dataset.i].sg : null;
  // (the times shown in front of the sections are not part of the quote)
  const clean = text.replace(/(^|\s)\d{1,2}:\d{2}(:\d{2})?(?=\s|$)/g, ' ').replace(/\s+/g, ' ').trim();
  return clean ? { text: clean, at: sg ? sg.start : 0, speaker: sg ? sg.speaker || '' : '' } : null;
}
// Text of a quote to share
function quoteText(e, q, from, speaker) {
  const web = (u) => (u && /^https?:\/\//i.test(u) ? u : '');
  const audio = isLocalEp(e) ? '' : web(e.audio_url).split('#')[0];
  const lines = [t('quote.wrap', { q }), '— ' + [speaker, e.title].filter(Boolean).join(', ') + ' · ' + e.show_title + ' (' + fmtClock(from) + ')',
    web(e.link), audio ? audio + (from ? '#t=' + from : '') : ''];
  return lines.filter(Boolean).join('\n');
}
// Breaks a text into lines of at most `max` pixels in the font of the context (long words are broken too)
function wrapLines(ctx, text, max) {
  const lines = []; let line = '';
  for (let word of text.split(' ')) {
    while (ctx.measureText(word).width > max) { let k = word.length - 1; while (k > 1 && ctx.measureText(word.slice(0, k)).width > max) k--; if (line) { lines.push(line); line = ''; } lines.push(word.slice(0, k)); word = word.slice(k); }
    const tryL = line ? line + ' ' + word : word;
    if (ctx.measureText(tryL).width > max && line) { lines.push(line); line = word; } else line = tryL;
  }
  if (line) lines.push(line);
  return lines;
}
// Draws the picture of a quote; resolves to the canvas
async function quoteCard(e, q, from, speaker) {
  const S = 1080, P = 90, cv = document.createElement('canvas'); cv.width = cv.height = S;
  const ctx = cv.getContext('2d');
  const css = getComputedStyle(document.documentElement);
  const accent = css.getPropertyValue('--accent').trim() || '#0b6b66';
  const font = getComputedStyle(document.body).fontFamily || 'sans-serif';
  const g = ctx.createLinearGradient(0, 0, S, S); g.addColorStop(0, accent); g.addColorStop(1, '#101418');
  ctx.fillStyle = g; ctx.fillRect(0, 0, S, S);
  // (a big quotation mark as decoration)
  ctx.fillStyle = 'rgba(255,255,255,0.18)'; ctx.font = `700 300px ${font}`; ctx.textBaseline = 'top'; ctx.fillText('“', P - 20, 10);
  // the quote: the largest font size (64 down to 30 px) at which it fits into the space above the footer; cut with … otherwise
  const boxH = 600, boxW = S - 2 * P;
  let size = 64, lines;
  for (; size >= 30; size -= 2) { ctx.font = `600 ${size}px ${font}`; lines = wrapLines(ctx, q, boxW); if (lines.length * size * 1.3 <= boxH) break; }
  const maxLines = Math.floor(boxH / (size * 1.3));
  if (lines.length > maxLines) { lines = lines.slice(0, maxLines); lines[maxLines - 1] = lines[maxLines - 1].replace(/\s*\S*$/, '') + ' …'; }
  ctx.fillStyle = '#fff'; ctx.font = `600 ${size}px ${font}`;
  const top = 230 + (boxH - lines.length * size * 1.3) / 2;
  lines.forEach((l, k) => ctx.fillText(l, P, top + k * size * 1.3));
  // footer: cover, episode, podcast, speaker and time
  const fy = S - P - 150;
  ctx.fillStyle = 'rgba(255,255,255,0.25)'; ctx.fillRect(P, fy - 40, boxW, 2);
  const img = await new Promise((res) => {
    const url = e.image_url || e.show_image; if (!url) { res(null); return; }
    const im = new Image(); im.crossOrigin = 'anonymous';
    const tm = setTimeout(() => res(null), 3000);
    im.onload = () => { clearTimeout(tm); res(im); }; im.onerror = () => { clearTimeout(tm); res(null); };
    im.src = art(url);
  });
  let tx = P;
  if (img) { ctx.save(); ctx.beginPath(); ctx.roundRect(P, fy, 150, 150, 16); ctx.clip(); ctx.drawImage(img, P, fy, 150, 150); ctx.restore(); tx = P + 180; }
  const tw = S - P - tx;
  const fit = (s, f) => { ctx.font = f; if (ctx.measureText(s).width <= tw) return s; let k = s.length; while (k > 1 && ctx.measureText(s.slice(0, k) + '…').width > tw) k--; return s.slice(0, k) + '…'; };
  ctx.fillStyle = '#fff'; ctx.fillText(fit(e.title, `700 36px ${font}`), tx, fy + 8);
  ctx.fillStyle = 'rgba(255,255,255,0.82)'; ctx.fillText(fit(e.show_title, `400 30px ${font}`), tx, fy + 58);
  ctx.fillStyle = 'rgba(255,255,255,0.65)'; ctx.fillText(fit([speaker, fmtClock(from)].filter(Boolean).join(' · '), `400 28px ${font}`), tx, fy + 104);
  return cv;
}
// Window to share a quote of episode `id` (text, start of its section in seconds, speaker)
async function shareQuote(id, text, at, speaker) {
  const e = await api.eps.get(id); if (!e) return;
  let q = String(text || '').replace(/\s+/g, ' ').trim(); if (!q) return;
  if (q.length > QUOTE_MAX) q = q.slice(0, QUOTE_MAX).replace(/\s+\S*$/, '') + ' …';
  const from = Math.max(0, Math.floor(at || 0));
  const plain = quoteText(e, q, from, speaker || '');
  const prev = h('textarea', { class: 'inp share-prev', readonly: '', rows: 5 }); prev.value = plain;
  const pic = h('div', { class: 'quote-pic' });
  const cv = await quoteCard(e, q, from, speaker || '');
  pic.append(cv);
  const saveImg = async () => {
    try {
      const r = await api.notes.saveQuote(cv.toDataURL('image/png'), `${e.show_title} - ${e.title} (${fmtClock(from).replace(/:/g, '-')})`);
      if (r) toast(t('quote.saved', { f: r.name }));
    } catch (err) { toast(errText(err)); }
  };
  const btns = [h('button', { class: 'btn sec', onclick: () => copyText(plain) }, t('share.copyText')),
    h('button', { class: 'btn' + (navigator.share ? ' sec' : ''), onclick: saveImg }, t('quote.saveImg'))];
  if (navigator.share) btns.push(h('button', { class: 'btn', onclick: () => navigator.share({ title: e.title, text: plain }).catch(() => {}) }, t('share.system')));
  const back = h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target === back) back.remove(); } },
    h('div', { class: 'sheet share quote-sheet', role: 'dialog', 'aria-label': t('quote.title') },
      h('button', { class: 'icon-btn x', title: t('set.close'), html: icon('close', 18), onclick: () => back.remove() }),
      h('h2', null, t('quote.title')), pic, prev,
      privateShows.has(e.show_id) ? h('div', { class: 'set-hint' }, t('share.private')) : null,
      h('div', { class: 'btns end' }, btns)));
  overlay.append(back);
}
// Shortcut 'quote': the section of the transcript playing now
async function quoteNow() {
  const e = state.ep; if (!e || e.live) return;
  const tr = await loadTranscript(e.id);
  if (!tr || !tr.timed || !tr.segments.length) { toast(t('quote.noTr')); return; }
  const i = chapterAt(tr.segments, media.currentTime);
  const sg = tr.segments[Math.max(0, i)];
  shareQuote(e.id, sg.text, sg.start, sg.speaker);
}

/* ---- People ---- */
const ROLE_KEYS = { host: 'role.host', 'co-host': 'role.cohost', cohost: 'role.cohost', guest: 'role.guest' };
const roleName = (r) => (ROLE_KEYS[r] ? t(ROLE_KEYS[r]) : cap(String(r || '')));
const initials = (name) => h('span', { class: 'ini' }, name.split(/\s+/).filter(Boolean).slice(0, 2).map((w) => w[0].toLocaleUpperCase(LOC)).join(''));
// Row of person chips (picture or initials, name, role); a person with several roles appears once
function peopleRow(list) {
  const seen = new Map();
  for (const p of list) { const o = seen.get(p.name_key); if (o) { if (!o.roles.includes(p.role)) o.roles.push(p.role); } else seen.set(p.name_key, { ...p, roles: [p.role] }); }
  return h('div', { class: 'people' }, [...seen.values()].map((p) => h('button', { class: 'person', title: t('person.open', { n: p.name }), onclick: () => { closeOverlay(); go({ name: 'person', key: p.name_key }); } },
    h('span', { class: 'av' }, p.img ? coverImg(p.img) : initials(p.name)),
    h('span', { class: 'pt' }, h('span', { class: 'pn' }, p.name), h('span', { class: 'pr' }, p.roles.map(roleName).join(', '))))));
}

/* ================= Pull to refresh ================= */
// At the top of a view, pulling further down (two fingers on the touchpad / mouse wheel upwards, or a finger on a touch screen) shows a
// circular arrow that turns with the pull; letting go once it is fully turned (PULL_AT) updates: on a show page that show, in 'Discover'
// the charts / results, elsewhere all podcasts. The pull only counts if the view was already at the top before (so that the momentum of
// fast scrolling upwards does not trigger it). The arrow keeps turning until the update is completely finished.
const PULL_AT = 110, PULL_MAX = 150;
// State of the full update (from 'refresh:state'); refreshIdle() resolves when no full update is running
let refreshRunning = false;
const refreshWaiters = [];
api.on('refresh:state', (s) => { refreshRunning = !!s.running; if (!refreshRunning) refreshWaiters.splice(0).forEach((f) => f()); });
const refreshIdle = () => (refreshRunning ? new Promise((res) => refreshWaiters.push(res)) : Promise.resolve());
const ptr = h('div', { id: 'ptr', html: icon('refresh', 20) });
document.body.append(ptr);
let pull = 0, pullTimer = null, ptrBusy = false, awayAt = 0;
// (also arriving at the top counts as scrolling - the momentum of the movement may still be coming)
let lastTop = 0;
main.addEventListener('scroll', () => { if (main.scrollTop > 0 || lastTop > 0) awayAt = performance.now(); lastTop = main.scrollTop; }, { passive: true });
function paintPull() {
  const r = main.getBoundingClientRect();
  ptr.style.left = r.left + main.clientWidth / 2 - 18 + 'px';
  ptr.style.top = r.top + 56 + 'px';
  ptr.style.opacity = ptrBusy ? 1 : Math.min(1, pull / PULL_AT);
  ptr.style.transform = `translateY(${ptrBusy ? 0 : Math.min(pull, PULL_AT) / 4 - 20}px) rotate(${ptrBusy ? 0 : (pull / PULL_AT) * 300}deg)`;
  ptr.classList.toggle('ready', pull >= PULL_AT || ptrBusy);
  ptr.classList.toggle('on', pull > 0 || ptrBusy);
}
const resetPull = () => { pull = 0; paintPull(); };
async function endPull() {
  if (pull < PULL_AT || ptrBusy) { resetPull(); return; }
  ptrBusy = true; pull = 0; ptr.classList.add('spin'); paintPull();
  const r = state.route || {};
  // The arrow turns until the update is completely finished (a full update that was already running - e.g. the one at startup - is waited
  // for too; the core reports its end with 'refresh:state')
  try {
    if (r.name === 'show') { await api.shows.refresh(r.id); toast(t('show.refreshed')); }
    else if (r.name === 'discover') await rerender();
    else { await api.shows.refresh(null); await refreshIdle(); }
  } catch (e) { toast(t('show.error', { e: errText(e) })); }
  ptrBusy = false; ptr.classList.remove('spin'); paintPull();
}
const pullable = () => main.scrollTop <= 0 && !ptrBusy && performance.now() - awayAt > 400 && !document.querySelector('#overlay > *');
main.addEventListener('wheel', (e) => {
  if (main.scrollTop > 0) awayAt = performance.now();
  if (e.deltaY > 0 && pull) { clearTimeout(pullTimer); resetPull(); return; }
  if (e.deltaY >= 0 || !pullable()) return;
  pull = Math.min(PULL_MAX, pull - e.deltaY * (e.deltaMode === 1 ? 16 : 1) * 0.5);
  paintPull();
  clearTimeout(pullTimer); pullTimer = setTimeout(endPull, 220);
}, { passive: true });
let touchY = null;
main.addEventListener('touchstart', (e) => { touchY = pullable() && e.touches.length === 1 ? e.touches[0].clientY : null; }, { passive: true });
main.addEventListener('touchmove', (e) => { if (touchY == null) return; pull = Math.max(0, Math.min(PULL_MAX, (e.touches[0].clientY - touchY) * 0.6)); paintPull(); }, { passive: true });
main.addEventListener('touchend', () => { if (touchY != null) { touchY = null; endPull(); } }, { passive: true });

/* ================= Updates ================= */
// The core looks for new versions (see update.rs). A newer one shows a button at the bottom of the sidebar and once per version a
// message. If the program can update itself (u.install), the update is downloaded in the background (setting 'updateAuto') and
// installed when the program quits; the button installs it right away ('Restart and update'). Otherwise the button opens the release page.
const updBtn = $('#update-state');
let updState = null;
async function installUpdate() {
  if (!(await askConfirm(t('upd.installTitle'), t('upd.installText', { v: updState.version }), t('upd.restart')))) return;
  saveProgress(true); flushListen();
  toast(t('upd.installing'), 60000);
  try { await api.update.install(); } catch (e) { toast(t('upd.error', { e: errText(e) }), 6000); }
}
function showUpdate(u) {
  if (!u || !['new', 'downloading', 'ready'].includes(u.state)) return;
  updState = u;
  if (u.state === 'downloading') updBtn.textContent = t('upd.downloading', { v: u.version, p: Math.round((u.progress || 0) * 100) });
  else if (u.state === 'ready') updBtn.textContent = t('upd.ready', { v: u.version });
  else updBtn.textContent = t('upd.available', { v: u.version });
  updBtn.title = u.install ? t('upd.restart') : u.url || '';
  updBtn.classList.remove('hidden');
  updBtn.onclick = () => { if (u.install) installUpdate(); else api.openExternal(u.url); };
  let seen = null; try { seen = localStorage.getItem('updateToast'); } catch {}
  const key = u.version + (u.state === 'ready' ? ':ready' : '');
  if (u.state !== 'downloading' && seen !== key) {
    toast(u.state === 'ready' ? t('upd.readyToast', { v: u.version }) : t('upd.toast', { v: u.version }), 5000);
    try { localStorage.setItem('updateToast', key); } catch {}
  }
}
api.on('update:state', showUpdate);
api.update.state().then(showUpdate).catch(() => {});

/* ================= Notifications ================= */
// System notifications (in the language of the UI) - each kind can be switched off in the settings (tab 'Other'):
//   new episodes      after an update (collected by the core, 'notify:new'); a show can be excluded in its info window
//   download finished only while the program is not in the foreground (otherwise the toast in the window shows it); several are collected
//   next episode      when the queue starts the next episode, only while the program is not in the foreground
// The core shows the notification (see notify in platform.rs). The notifications of the system do not tell the program about a click,
// so the matching place opens when the window comes to the front within two minutes after the notification (usually by a click on it).
let notifyAction = null;
function notify(title, body, onClick) {
  api.notify(title, body).then((shown) => { if (shown && onClick) notifyAction = { run: onClick, until: Date.now() + 120000 }; }).catch(() => {});
}
window.addEventListener('focus', () => {
  const a = notifyAction; notifyAction = null;
  if (a && Date.now() < a.until) a.run();
});
// Names of shows as a short list: 'A, B and 3 more'
const showList = (names) => (names.length <= 2 ? names.join(', ') : names.slice(0, 2).join(', ') + t('notify.andMore', { n: names.length - 2 }));
api.on('notify:new', (list) => {
  if (SET.notifyNew === false || !list.length) return;
  const total = list.reduce((n, x) => n + x.eps.length, 0);
  if (list.length === 1) {
    const { show, eps } = list[0];
    notify(show.title, eps.length === 1 ? eps[0].title : t('notify.newEps', { n: eps.length }), () => {
      go({ name: 'show', id: show.id });
      if (eps.length === 1) openEpisode(eps[0].id);
    });
  } else notify(t('notify.newEps', { n: total }), showList(list.map((x) => x.show.title)), () => go({ name: 'latest' }));
});
// A subscribed show went live (see notify_live in updater.rs): the click opens the show page
api.on('notify:live', ({ show, item }) => {
  if (SET.notifyNew === false) return;
  notify(t('live.notify', { s: show.title }), item.title, () => go({ name: 'show', id: show.id }));
});
let dlDoneIds = [], dlDoneTimer = null;
async function notifyDownloads() {
  const ids = dlDoneIds; dlDoneIds = [];
  if (ids.length === 1) {
    const e = await api.eps.get(ids[0]);
    if (e) notify(t('notify.dlDone'), `${e.title} – ${e.show_title}`, () => go({ name: 'downloads' }));
  } else if (ids.length) notify(t('notify.dlDoneMany', { n: ids.length }), '', () => go({ name: 'downloads' }));
}

// Download state of an episode has changed (waiting / downloading / done / error)
api.on('dl:state', (d) => {
  if (d.state && d.state !== 'done') state.dl.set(d.id, { ...state.dl.get(d.id), ...d }); else state.dl.delete(d.id);
  patchEpisode(d.id, { dl_state: d.state === 'done' ? 'done' : d.state });
  if (d.state === 'done' && SET.notifyDl !== false && !document.hasFocus()) { dlDoneIds.push(d.id); clearTimeout(dlDoneTimer); dlDoneTimer = setTimeout(notifyDownloads, 2000); }
  if (d.state === 'done') toast(t('toast.dlDone'));
  if (d.state === 'error') toast(t('toast.dlFail'), 2600, true);
});
// Download progress: only update the progress ring (no rebuild of the list)
api.on('dl:progress', (d) => {
  const cur = state.dl.get(d.id) || { state: 'downloading' };
  Object.assign(cur, d); state.dl.set(d.id, cur);
  const pct = d.total ? Math.round((d.received / d.total) * 100) : 0;
  document.querySelectorAll(`[data-dl="${d.id}"] .ring`).forEach((r) => { r.style.setProperty('--p', pct); r.classList.toggle('ind', !d.total); });
});
// Progress of the full update ('Refreshing 3/20...') in the sidebar
api.on('refresh:state', (s) => {
  $('#refresh-state').textContent = s.running ? t('refresh.state', { done: s.done, total: s.total }) : '';
});

/* ================= Sidebar buttons ================= */
// 'Refresh all' updates every subscribed podcast (progress arrives via 'refresh:state'); the other buttons are wired up in the sections below
$('#btn-refresh').onclick = () => { api.shows.refresh(null); };
/* ================= OPML import / export ================= */

// Does a podcast pass the selection filter? Mirrors passes_filter() in opml.rs.
// filter = null means "everything"; otherwise { langs, cats } where '' stands for "unknown" (no language / no category).
// A podcast passes if its language is selected and at least one of its categories is selected.
const passesFilter = (language, cats, filter) => !filter
  || (filter.langs.includes(language || '') && (cats.length ? cats : ['']).some((c) => filter.cats.includes(c)));

// Selection dialog shared by OPML export and import.
//  - The option "All" is checked at the start and stands directly under the heading; while it is checked, every language and category is checked too.
//  - Unchecking a single language/category unchecks "All"; checking every entry again checks "All" again.
//  - Unchecking "All" clears every language and category.
// Options: title/hint/summary = texts, items = [{ language, cats }] (one per podcast on offer), countKey = translation key of the
// "n of total" line, goLabel = text of the confirm button, onGo(filter) = called with the filter (null = everything),
// onCancel = called when the dialog is dismissed with the cancel button or the close button,
// failed = optional [{ url, title, error }]: podcasts that could not be loaded; they are listed with the reason in a collapsible section under the summary,
// onRetry(progress, isOpen) = optional async function behind the "check again" link next to that section; progress({ done, total }) reports its
// progress and isOpen() tells whether this dialog is still on screen (the user may close it while the check is running). It returns true if it took over (it opened an updated dialog, or the import was cancelled meanwhile) and false if nothing changed.
// pick = true (import): the items have { url, title }; a collapsible list shows the podcasts that would be imported, each with its own
// checkbox (all checked at the start), and below them the filters of languages and categories. A podcast excluded by the language/category
// selection is shown unchecked and dimmed. onGo then gets the addresses of the checked podcasts as a second argument.
function openSelectionDialog({ title, hint, summary, failed, onRetry, items, countKey, goLabel, onGo, onCancel, pick }) {
  closeOverlay();
  // Collect the options and how many podcasts belong to each; '' stands for "unknown"
  const langCount = new Map(), catCount = new Map();
  for (const it of items) {
    const l = it.language || '';
    langCount.set(l, (langCount.get(l) || 0) + 1);
    for (const c of new Set(it.cats.length ? it.cats : [''])) catCount.set(c, (catCount.get(c) || 0) + 1);
  }
  // Options sorted by label, "unknown" last
  const options = (map, label) => [...map].map(([v, n]) => ({ v, n, label: v === '' ? t('info.langNone') : label(v) }))
    .sort((a, b) => (a.v === '') - (b.v === '') || a.label.localeCompare(b.label, LOC));
  const dims = [
    { key: 'langs', title: t('flt.lang'), opts: options(langCount, langName) },
    { key: 'cats', title: t('flt.cat'), opts: options(catCount, (c) => c) },
  ];
  // Current selection: everything is selected at the start
  const sel = { langs: new Set(dims[0].opts.map((o) => o.v)), cats: new Set(dims[1].opts.map((o) => o.v)) };
  const boxes = []; // all option checkboxes, so that "All" can set them in bulk
  const isAll = () => dims.every((d) => d.opts.every((o) => sel[d.key].has(o.v)));
  const currentFilter = () => (isAll() ? null : { langs: [...sel.langs], cats: [...sel.cats] });
  const dismiss = () => { closeOverlay(); if (onCancel) onCancel(); };

  const allBox = h('input', { type: 'checkbox', checked: '' });
  const count = h('div', { class: 'ro' });
  let busy = false; // true while the failed podcasts are checked again (the import must not start meanwhile)
  // Podcasts unchecked in the list of new podcasts (pick)
  const off = new Set();
  const chosen = () => items.filter((it) => passesFilter(it.language, it.cats, currentFilter()) && !(pick && off.has(it.url)));
  const goBtn = h('button', { class: 'btn', onclick: () => { const f = currentFilter(), urls = pick ? chosen().map((it) => it.url) : undefined; closeOverlay(); onGo(f, urls); } }, goLabel);
  const pickRows = []; // [{ it, cb, row }]
  const pickHead = h('summary');
  // Re-sync "All", the counter, the list of new podcasts and the confirm button with the current selection
  const update = () => {
    const f = currentFilter();
    allBox.checked = isAll();
    const n = chosen().length;
    count.textContent = t(countKey, { n, total: items.length });
    goBtn.disabled = busy || n === 0;
    for (const { it, cb, row } of pickRows) {
      const passes = passesFilter(it.language, it.cats, f);
      cb.disabled = !passes; cb.checked = passes && !off.has(it.url);
      row.classList.toggle('off', !passes); row.title = passes ? it.url : t('imp.excluded');
    }
    if (pick) pickHead.textContent = t('imp.newList', { n, total: items.length });
  };
  // List of the new podcasts (pick): sorted by name, 'All' / 'None' at the top
  const pickList = pick && items.length ? (() => {
    for (const it of [...items].sort((a, b) => String(a.title).localeCompare(String(b.title), LOC, { sensitivity: 'base', numeric: true }))) {
      const cb = h('input', { type: 'checkbox', checked: '', onchange: (ev) => { if (ev.target.checked) off.delete(it.url); else off.add(it.url); update(); } });
      pickRows.push({ it, cb, row: h('label', { class: 'chk-i' }, cb, it.title || it.url) });
    }
    const setAll = (on) => { for (const { it, cb } of pickRows) if (!cb.disabled) { if (on) off.delete(it.url); else off.add(it.url); } update(); };
    return h('details', { class: 'faillist picklist' }, pickHead,
      h('div', { class: 'pick-btns' }, h('button', { class: 'link-btn', onclick: () => setAll(true) }, t('imp.pickAll')), h('button', { class: 'link-btn', onclick: () => setAll(false) }, t('imp.pickNone'))),
      h('div', { class: 'pick-box' }, pickRows.map((r) => r.row)),
      // (with the import the filters of languages and categories sit in this list, below the podcasts)
      h('div', { class: 'expcols' }, dims.filter((d) => d.opts.length).map(list)));
  })() : null;
  // "All" checked -> select everything, unchecked -> clear everything
  allBox.onchange = () => {
    for (const d of dims) sel[d.key] = new Set(allBox.checked ? d.opts.map((o) => o.v) : []);
    boxes.forEach((cb) => { cb.checked = allBox.checked; });
    update();
  };
  // One list of checkboxes (languages or categories) with the number of podcasts per entry (a declaration: the list of new podcasts above
  // already uses it)
  function list(d) {
    return h('div', { class: 'explist' }, h('h3', null, d.title),
      h('div', { class: 'expbox' }, d.opts.map((o) => {
        const cb = h('input', { type: 'checkbox', checked: '', onchange: (ev) => { if (ev.target.checked) sel[d.key].add(o.v); else sel[d.key].delete(o.v); update(); } });
        boxes.push(cb);
        return h('label', { class: 'chk-i' }, cb, `${o.label} (${o.n})`);
      })));
  }
  // "Check again": loads the podcasts that could not be imported once more; on success the dialog is rebuilt with the new lists and numbers
  const recheck = h('button', { class: 'link-btn', onclick: async () => {
    busy = true; recheck.disabled = true; update();
    const took = await onRetry((d) => { recheck.textContent = t('imp.rechecking', d); }, () => sheet.isConnected);
    if (took) return;
    busy = false; recheck.disabled = false; recheck.textContent = t('imp.recheck'); update();
    toast(t('imp.stillFailed'));
  } }, t('imp.recheck'));
  const sheet = h('div', { class: 'sheet export' },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: dismiss, html: icon('close', 18) }),
    h('h2', null, title),
    h('label', { class: 'chk-i all' }, allBox, t('sel.all')),
    h('div', { class: 'set-ver left' }, hint),
    summary ? h('div', { class: 'ro' }, summary) : null,
    // Collapsible list with the names of the podcasts that cannot be imported (the full address is shown as a tooltip)
    failed && failed.length ? h('div', { class: 'failrow' },
      h('details', { class: 'faillist' }, h('summary', null, t('imp.failedList', { n: failed.length })),
        h('ul', null, failed.map((f) => h('li', { title: f.url }, f.title, f.error ? h('span', { class: 'why' }, ' – ' + errText(f.error)) : null)))),
      onRetry ? recheck : null) : null,
    pickList,
    pickList ? null : h('div', { class: 'expcols' }, dims.filter((d) => d.opts.length).map(list)),
    count,
    h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: dismiss }, t('info.cancel')), goBtn));
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) dismiss(); } }, sheet));
  update();
}

// Export: ask what to export, then let the core write the file and report the number of podcasts.
async function runExport(filter) {
  const n = await api.opml.export(filter);
  if (n) toast(t('opml.exportedN', { n }));
}
function openExportDialog() {
  openSelectionDialog({
    title: t('exp.title'), hint: t('exp.hint'),
    items: state.shows.map((s) => ({ language: s.language || '', cats: showCats(s) })),
    countKey: 'exp.count', goLabel: t('exp.go'), onGo: runExport,
  });
}
$('#btn-export').onclick = openExportDialog;

// Import: pick a file, analyse its feeds (progress dialog), let the user choose what to import, then subscribe.
// Podcasts that are already subscribed are never added again (the core checks this at every step).
async function startImport() {
  const p = await api.opml.pick();
  if (!p) return; // file dialog cancelled
  if (p.error || !p.unique) { toast(t('imp.invalid')); return; }
  // Progress dialog while the core downloads every feed once to learn its language and categories
  closeOverlay();
  const text = h('div', { class: 'ro' }, t('imp.analyzing', { done: 0, total: p.unique }));
  const bar = h('i', { style: 'width:0%' });
  const off = api.on('opml:progress', (d) => { text.textContent = t(d.retry ? 'imp.retrying' : 'imp.analyzing', d); bar.style.width = (d.done / d.total) * 100 + '%'; });
  const progressSheet = h('div', { class: 'sheet-back' }, h('div', { class: 'sheet export' },
    h('h2', null, t('imp.title')), text, h('div', { class: 'tb', style: 'margin:12px 0' }, bar),
    h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: () => { api.opml.cancel(); closeOverlay(); } }, t('info.cancel')))));
  overlay.append(progressSheet);
  const r = await api.opml.analyze();
  off();
  if (!r || r.cancelled) return;
  // The progress dialog was closed meanwhile (Escape / click outside): do not pop up the selection dialog, cancel the import
  if (!progressSheet.isConnected) { api.opml.cancel(); return; }
  showSelection(r);
}
// Shows the selection dialog for an analysis result r = { total, dup, fail, failed, items } and handles the import when confirmed.
// The "check again" link repeats the analysis for the failed podcasts; if that changes anything, the dialog is shown again with updated numbers
// (the selection is reset to "All" then, because new languages/categories may have appeared).
function showSelection(r) {
  openSelectionDialog({
    title: t('imp.title'), hint: t('imp.hint'), summary: [t('imp.sumNew', { n: r.items.length }), t('imp.sumDup', { n: r.dup }), t('imp.sumFail', { n: r.fail })].join(' · '), failed: r.failed,
    onRetry: async (progress, isOpen) => {
      const off = api.on('opml:progress', progress);
      let r2;
      try { r2 = await api.opml.retry(); } finally { off(); }
      if (!r2 || r2.cancelled) return true; // the import was cancelled meanwhile
      if (!isOpen()) { api.opml.cancel(); return true; } // the dialog was closed meanwhile: do not bring it back
      if (r2.items.length === r.items.length && r2.fail === r.fail && r2.dup === r.dup) return false; // nothing changed
      showSelection(r2);
      return true;
    },
    items: r.items, countKey: 'imp.count', goLabel: t('imp.go'), onCancel: () => api.opml.cancel(), pick: true,
    onGo: async (filter, urls) => {
      // The subscriptions are created in the background after the dialog is closed, and the shows only appear in the overview
      // once everything is done. A hint in the sidebar (with progress) tells the user that the import is still working.
      const hint = $('#import-state');
      hint.textContent = t('imp.running', { done: 0, total: 1 });
      const stop = api.on('opml:progress', (d) => { if (d.run) hint.textContent = t('imp.running', d); });
      let res;
      try { res = await api.opml.run(filter, urls); } finally { stop(); }
      if (!res) { hint.textContent = ''; return; }
      hint.textContent = t('imp.finishing');
      toast(t('opml.result', { ok: res.ok, total: res.total }) + (res.dup ? t('opml.dup', { n: res.dup }) : '') + (res.fail ? t('opml.fail', { n: res.fail }) : '') + (res.skipped ? t('opml.skipped', { n: res.skipped }) : ''));
      try { await loadShows(); updateBadges(); await go({ name: 'shows' }); } finally { hint.textContent = ''; }
    },
  });
}
$('#btn-import').onclick = startImport;

/* ---- Import from other podcast apps (since 3.5.2, see appimport.rs) ---- */
// A window that explains where the export of each app is, then (after choosing the file) shows what was found: the app, its subscriptions
// (with the choice to subscribe those not here yet) and the episodes with something heard. The import itself subscribes (with progress)
// and applies the history; the result is shown at the end.
const AI_APPS = { antennapod: 'AntennaPod', pocketcasts: 'Pocket Casts', apple: 'Apple Podcasts' };
async function openAppImport() {
  closeOverlay();
  const body = h('div', { class: 'ai-body' });
  const sheet = h('div', { class: 'sheet ai-sheet', role: 'dialog', 'aria-label': t('ai.title') },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: () => { api.appImport.cancel(); closeOverlay(); }, html: icon('close', 18) }),
    h('h2', null, t('ai.title')), body);
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) { api.appImport.cancel(); closeOverlay(); } } }, sheet));
  const hasApple = !MOBILE && (await api.appImport.hasApple().catch(() => false));
  const start = (msg) => {
    body.replaceChildren(
      h('p', null, t('ai.intro')),
      h('ul', { class: 'ai-how' }, h('li', null, h('b', null, 'AntennaPod: '), t('ai.howAp')), h('li', null, h('b', null, 'Pocket Casts: '), t('ai.howPc')),
        h('li', null, h('b', null, 'Apple Podcasts: '), t('ai.howApple'))),
      msg ? h('div', { class: 'ai-err', role: 'alert' }, msg) : null,
      h('div', { class: 'btns end' },
        hasApple ? h('button', { class: 'btn sec', onclick: () => pick(true) }, t('ai.apple')) : null,
        h('button', { class: 'btn', onclick: () => pick(false) }, t('ai.choose'))));
  };
  const pick = async (apple) => {
    const r = await (apple ? api.appImport.readApple() : api.appImport.read()).catch(() => ({ error: 'read' }));
    if (!r || !sheet.isConnected) return;
    if (r.error) { start(t(r.error === 'unknown' ? 'ai.unknown' : 'ai.readError')); return; }
    const sub = h('input', { type: 'checkbox', ...(r.newShows ? { checked: '' } : { disabled: '' }) });
    body.replaceChildren(
      h('p', { class: 'ai-found' }, t('ai.found', { app: AI_APPS[r.app] || r.app })),
      h('ul', null, h('li', null, t('ai.shows', { n: r.shows })), h('li', null, t('ai.eps', { n: r.eps }))),
      r.noUrls ? h('div', { class: 'set-hint flat' }, t('ai.pcHint')) : h('label', { class: 'set-check' }, sub, t('ai.subscribe', { n: r.newShows })),
      h('div', { class: 'set-hint flat' }, t('ai.rules')),
      h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: () => { api.appImport.cancel(); start(); } }, t('ai.other')),
        h('button', { class: 'btn ai-go', onclick: () => runImport(!r.noUrls && sub.checked) }, t('ai.go'))));
  };
  const runImport = async (subscribe) => {
    const text = h('div', { class: 'ro', role: 'status' }, t('ai.working'));
    const bar = h('i', { style: 'width:0%' });
    body.replaceChildren(text, h('div', { class: 'tb', style: 'margin:12px 0' }, bar));
    const off = api.on('appimport:progress', (d) => { text.textContent = t('ai.subscribing', d); bar.style.width = (d.done / d.total) * 100 + '%'; });
    let r;
    try { r = await api.appImport.run(subscribe); } catch { r = null; } finally { off(); }
    if (!sheet.isConnected) return;
    if (!r) { start(t('ai.readError')); return; }
    body.replaceChildren(
      h('p', { class: 'ai-done', role: 'status' }, t('ai.done')),
      h('ul', { class: 'ai-result' }, [
        r.subscribed || r.failed ? t('ai.rSub', { n: r.subscribed }) + (r.failed ? ' · ' + t('ai.rFail', { n: r.failed }) : '') : null,
        t('ai.rPlayed', { n: r.played }), t('ai.rPos', { n: r.positions }), t('ai.rFav', { n: r.favs }),
        r.missing ? t('ai.rMissing', { n: r.missing }) : null].filter(Boolean).map((x) => h('li', null, x))),
      h('div', { class: 'btns end' }, h('button', { class: 'btn', onclick: closeOverlay }, t('ai.close'))));
    await loadShows(); updateBadges(); rerender();
  };
  start();
}
$('#btn-appimport').onclick = openAppImport;
/* ---- Local audio files and audio books (since 3.5.3, see local.rs): desktop only ---- */
// Choose a folder: it becomes a podcast (or one per book in it); then its page (one) or the show overview (several)
async function addLocalFolder() {
  const r = await api.local.addFolder().catch((e) => { toast(errText(e)); return null; });
  if (!r) return;
  if (r.none) { toast(t('local.none')); return; }
  await loadShows(); updateBadges();
  toast(t('local.added', { n: r.added.length }));
  go(r.added.length === 1 ? { name: 'show', id: r.added[0] } : { name: 'shows' });
}
if (MOBILE) $('#btn-local').remove(); else $('#btn-local').onclick = addLocalFolder;
/* ================= Search ================= */
// The search field only searches; what it searches depends on the current view:
//   Discover            the whole Apple podcast directory (charts are replaced by the search results)
//   Recommendations          the started and the new episodes shown there
//   Shows               the subscribed shows
//   Latest episodes, Up next, Saved, Downloads   the episodes of that view
//   show page           the episodes of that show
//   Transcripts         the transcripts of all episodes in the search index
// The filters of a view (show filter, download filter, country/category of Discover) still apply to the results. The search text is part
// of the route (route.q); switching to another view clears it. Independent of the view the user chooses which fields are searched:
// podcast names, episode titles, podcast descriptions and transcripts (all by default, at least one stays selected; remembered in the
// browser storage). The view 'Transcripts' always searches the transcripts of all episodes.
// The transcripts (field 'tr', search index - see trindex.rs) are a fourth field; a hit there shows the place in the transcript in the
// episode row.
state.searchFields = { name: true, eps: true, desc: true, tr: true, notes: true };
try { const f = JSON.parse(localStorage.getItem('searchFields') || 'null'); if (f) Object.assign(state.searchFields, f); } catch {}
if (!['name', 'eps', 'desc', 'tr', 'notes'].some((k) => state.searchFields[k])) state.searchFields = { name: true, eps: true, desc: true, tr: true, notes: true };
// (notes = the own notes of episodes and bookmarks, since 3.4.1)
const SEARCH_FIELDS = [['name', 'search.name'], ['eps', 'search.eps'], ['desc', 'search.desc'], ['tr', 'search.tr'], ['notes', 'search.notes']];
// Search text and fields of a route, as used by the views and the database (q = '' means: no search)
const searchOf = (route) => ({ q: ((route && route.q) || '').trim(), fields: { ...state.searchFields } });
// Extra text for the page header while a search is active ('' without a search)
const searchSub = (q) => (q ? t('search.for', { q }) : '');
// Notice for a search without hits
const noHits = (q) => h('div', { class: 'empty' }, ic('search', 40), h('h3', null, t('search.none', { q })), t('search.noneSub'));
const searchInput = $('#search');
// Shows the route's search text in the field and adapts the placeholder to the view (called by go() and after a language change):
// next to the magnifier the placeholder names the searched area (the view, 'Podcast directory' or 'This show') - short so that it fits
// into the sidebar in every language; the tooltip says it in full ('Search in ...').
// The text is only replaced if it differs from what was typed (apart from spaces at the ends) so that typing is not disturbed.
function syncSearchField() {
  const r = state.route || { name: 'home' };
  if (searchInput.value.trim() !== (r.q || '')) searchInput.value = r.q || '';
  const area = r.name === 'discover' ? t('search.phDir') : r.name === 'show' ? t('search.phShow') : r.name === 'person' ? t('search.phPerson') : r.name === 'playlist' ? t('search.phPlaylist') : t('nav.' + (VIEWS[r.name] ? r.name : 'home'));
  searchInput.placeholder = area;
  searchInput.title = t('search.phIn', { v: area });
}
// Runs the search in the current view: the view is rebuilt with the new search text (without a new history entry)
function runSearch(v) {
  const r = state.route || { name: 'home' };
  const q = v.trim();
  if ((r.q || '') === q) return;
  const next = { ...r }; if (q) next.q = q; else delete next.q;
  go(next, { replace: true });
}
// Search while typing: after a short pause (Discover asks the internet, so it waits longer) or immediately with Enter
let st;
searchInput.addEventListener('input', (e) => { clearTimeout(st); const v = e.target.value; st = setTimeout(() => runSearch(v), state.route && state.route.name === 'discover' ? 450 : 200); });
searchInput.addEventListener('keydown', (e) => { if (e.key === 'Enter') { clearTimeout(st); runSearch(e.target.value); } });
// Button in the search field: menu with the fields that are searched. The last selected field cannot be deselected.
// The button is highlighted while not all fields are selected. A change repeats an active search.
const searchOptsBtn = $('#search-opts');
const paintSearchOpts = () => { searchOptsBtn.classList.toggle('on', SEARCH_FIELDS.some(([k]) => !state.searchFields[k])); searchOptsBtn.title = t('search.opts'); };
searchOptsBtn.onclick = () => {
  closeOverlay();
  const r = searchOptsBtn.getBoundingClientRect();
  const boxes = [];
  const sync = () => { const n = boxes.filter((b) => b.checked).length; boxes.forEach((b) => { b.disabled = b.checked && n === 1; }); };
  const panel = h('div', { class: 'menu chklist' }, h('div', { class: 'menu-h' }, t('search.in')),
    SEARCH_FIELDS.map(([k, key]) => {
      const cb = h('input', { type: 'checkbox', ...(state.searchFields[k] ? { checked: '' } : {}), onchange: (ev) => {
        state.searchFields[k] = ev.target.checked; sync(); paintSearchOpts();
        try { localStorage.setItem('searchFields', JSON.stringify(state.searchFields)); } catch {}
        if (state.route && state.route.q) go(state.route, { replace: true });
      } });
      boxes.push(cb);
      return h('label', { class: 'chk-i' }, cb, t(key));
    }));
  overlay.append(panel); sync();
  panel.style.left = Math.max(8, Math.min(r.left, innerWidth - panel.offsetWidth - 8)) + 'px';
  panel.style.top = r.bottom + 4 + 'px';
};

/* ================= Add a feed ================= */
// Window for subscribing to a podcast by the address of its feed (works with and without 'Discover'). Duplicates are recognised by the
// core; then the existing show is opened. If the feed arrives but cannot be read, a link saves it to a file for analysis.
function openAddFeed() {
  closeOverlay();
  const inp = h('input', { class: 'inp', type: 'url', placeholder: 'https://…', spellcheck: 'false', autocomplete: 'off' });
  const err = h('div', { class: 'ro err' });
  const goBtn = h('button', { class: 'btn' }, t('show.subscribe'));
  // Login of a private feed (see auth.rs): the fields appear when the server asks for it (answer 'AUTH_REQUIRED') or with the link below
  const user = h('input', { class: 'inp', type: 'text', autocomplete: 'username', spellcheck: 'false' });
  const pass = h('input', { class: 'inp', type: 'password', autocomplete: 'current-password' });
  const login = h('div', { class: 'feed-login hidden' }, h('div', { class: 'set-hint flat' }, ic('lock', 14), ' ', t('auth.hint')),
    h('div', { class: 'two' }, h('div', { class: 'fld' }, h('label', null, t('auth.user')), user), h('div', { class: 'fld' }, h('label', null, t('auth.pass')), pass)));
  const showLogin = () => { login.classList.remove('hidden'); loginLink.classList.add('hidden'); };
  const loginLink = h('button', { class: 'link-btn', onclick: () => { showLogin(); user.focus(); } }, ic('lock', 13), ' ', t('auth.private'));
  const submit = async () => {
    const url = inp.value.trim();
    if (!/^https?:\/\/\S+$/i.test(url)) { err.textContent = t('feed.invalid'); inp.focus(); return; }
    goBtn.disabled = true; err.textContent = t('disc.loadShow');
    try {
      const withLogin = !login.classList.contains('hidden') && user.value.trim();
      const r = await api.shows.subscribe(url, withLogin ? user.value.trim() : null, withLogin ? pass.value : null);
      if (withLogin) loadPrivateShows();
      closeOverlay(); await loadShows(); updateBadges();
      toast(r.duplicate ? t('dupe.added', { t: r.title }) : t('disc.added', { t: r.title || url }));
      go({ name: 'show', id: r.showId });
    } catch (e) {
      goBtn.disabled = false;
      // The server wants a login, or refused the one given: show the fields
      if (/^AUTH_(REQUIRED|FAILED)/.test(errText(e))) {
        showLogin(); err.textContent = t(errText(e).startsWith('AUTH_FAILED') ? 'auth.failed' : 'auth.required');
        (user.value ? pass : user).focus(); return;
      }
      err.replaceChildren(t('disc.feedErr', { e: errText(e) }));
      // The feed arrived but could not be read: offer to save it for an analysis of the defect
      if (!/^(HTTP \d|net::|Timeout|Invalid feed URL)/.test(errText(e))) err.append(' ', h('button', { class: 'link-btn', onclick: async () => {
        const r = await api.feed.saveDebug(url, t('feed.saveDebug'));
        if (r === 'saved') toast(t('feed.savedDebug'));
      } }, t('feed.saveDebug')));
    }
  };
  goBtn.onclick = submit;
  for (const x of [inp, user, pass]) x.addEventListener('keydown', (e) => { if (e.key === 'Enter') submit(); });
  const sheet = h('div', { class: 'sheet export' },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
    h('h2', null, t('feed.title')),
    h('div', { class: 'set-ver left' }, t('feed.hint')),
    h('div', { class: 'fld' }, h('label', null, t('feed.url')), inp), loginLink, login, err,
    h('div', { class: 'btns end' }, h('button', { class: 'btn sec', onclick: closeOverlay }, t('info.cancel')), goBtn));
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) closeOverlay(); } }, sheet));
  inp.focus();
}
$('#btn-addfeed').onclick = openAddFeed;

// Podcast information: window for viewing and editing the details of a show
/* ================= Podcast information ================= */
// Languages offered in the info window (plus the one given in the feed)
const LANG_CODES = ['af', 'ar', 'bg', 'ca', 'cs', 'cy', 'da', 'de', 'el', 'en', 'es', 'et', 'eu', 'fa', 'fi', 'fr', 'ga', 'gl', 'he', 'hi', 'hr', 'hu', 'id', 'is', 'it', 'ja', 'ko', 'lt', 'lv', 'mk', 'ms', 'nl', 'no', 'pl', 'pt', 'ro', 'ru', 'sk', 'sl', 'sq', 'sr', 'sv', 'th', 'tr', 'uk', 'vi', 'zh'];
// Date in the UI language; '-' if unknown
const fmtFull = (ms) => (ms ? new Intl.DateTimeFormat(LOC, { dateStyle: 'medium' }).format(new Date(ms)) : '–');
// Info window: editable are name, publisher, description, copyright, categories (comma separated), language and auto-download;
// feed URL, episode counts and dates are read-only. If something was changed manually, 'Reset to feed information' appears.
// The update state shows the last successful update and - only if there were any - the failed attempts since then (with the last error).
// For a permanently unreachable podcast a notice and the buttons 'Try again' and 'Search the directory for a new address' follow.
// At the bottom left (next to Cancel/Save) every subscribed podcast has a button to unsubscribe (asks first, see confirmUnsub).
async function openShowInfo(id) {
  const i = await api.shows.info(id); if (!i) return;
  closeOverlay();
  const inp = (value, extra) => h('input', { class: 'inp', type: 'text', value: value || '', ...extra });
  const name = inp(i.title), pub = inp(i.author), copy = inp(i.copyright), cats = inp(i.cats.join(', '), { placeholder: t('info.catsHint') });
  const desc = h('textarea', { class: 'inp', rows: '6' }); desc.value = i.description || '';
  const codes = [...new Set([...LANG_CODES, ...(i.language ? [i.language] : [])])].map((c) => [c, langName(c)]).sort((a, b) => a[1].localeCompare(b[1], LOC));
  const lang = h('select', { class: 'sel inp' }, [h('option', { value: '' }, t('info.langNone')), ...codes.map(([c, n]) => h('option', { value: c, ...(c === i.language ? { selected: '' } : {}) }, n))]);
  const auto = h('input', { type: 'checkbox', ...(i.auto_download ? { checked: '' } : {}) });
  const notif = h('input', { type: 'checkbox', ...(i.notify ? { checked: '' } : {}) });
  // own groups of the podcast, comma separated (see groups.rs)
  const grp = inp((i.groups || []).join(', '), { placeholder: t('grp.hint') });
  // put new episodes into 'Up next' (no / at the end / at the top, see updater::auto_queue)
  const aq = h('select', { class: 'sel inp' }, AQ_MODES.map((k, v) => h('option', { value: String(v), ...(v === (i.auto_queue || 0) ? { selected: '' } : {}) }, t('aq.' + k))));
  // number of downloads kept for this podcast ('' = as in the settings)
  const keepName = (n) => (n ? t('set.keepNewest', { n }) : t('set.keepAll'));
  const keepN = h('select', { class: 'sel inp' }, [['', t('info.keepDefault', { v: keepName(SET.dlKeepN || 0) })], ...[0, ...DL_KEEP].map((n) => [String(n), keepName(n)])]
    .map(([v, l]) => h('option', { value: v, ...(v === (i.dl_keep_n == null ? '' : String(i.dl_keep_n)) ? { selected: '' } : {}) }, l)));
  const fld = (label, ctl) => h('div', { class: 'fld' }, h('label', null, label), ctl);
  const ro = (label, text) => fld(label, h('div', { class: 'ro' }, text));
  // Save: sends the input to the core and updates the display
  const save = async () => {
    await api.shows.update(i.id, { title: name.value, author: pub.value, description: desc.value, copyright: copy.value, cats: cats.value.split(','), language: lang.value, auto_download: auto.checked, notify: notif.checked, auto_queue: +aq.value, ...(i.subscribed ? { groups: grp.value.split(',') } : {}), dl_keep_n: keepN.value === '' ? null : +keepN.value });
    closeOverlay(); await loadShows(); updateBadges(); toast(t('info.saved'));
    if (state.route && ['shows', 'show'].includes(state.route.name)) rerender();
  };
  const sheet = h('div', { class: 'sheet info' },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
    h('div', { class: 'top' }, cover(i.image_url), h('div', { class: 'grow' }, fld(t('info.name'), name), fld(t('info.publisher'), pub))),
    fld(t('info.desc'), desc), fld(t('info.copyright'), copy),
    ro(isLocalUrl(i.feed_url) ? t('local.badge') : t('info.url'), isLocalUrl(i.feed_url) ? i.feed_url.slice(6) : i.feed_url),
    ro(t('info.eps'), t('info.epsCount', { n: i.ep_count }) + ', ' + t('info.epsUnplayed', { n: i.unplayed })),
    fld(t('info.cats'), cats), fld(t('info.lang'), lang),
    h('div', { class: 'two' }, ro(t('info.updated'), fmtFull(i.latest)), ro(t('info.subscribed'), fmtFull(i.added_at))),
    h('div', { class: 'two' }, ro(t('info.lastOk'), i.last_refresh ? t('info.lastOkVal', fmtDayTime(i.last_refresh)) : '–'),
      i.fail_count > 0 ? ro(t('info.fails'), t('info.failsVal', { n: i.fail_count, e: i.last_error })) : null),
    i.dead ? h('div', { class: 'deadbox' },
      h('div', { class: 'ro' }, t('info.dead', { d: fmtFull(i.first_fail) })),
      h('div', { class: 'btns' },
        h('button', { class: 'btn sec sm', onclick: async (ev) => {
          const b = ev.currentTarget; b.disabled = true; b.textContent = t('info.retrying');
          try { await api.shows.refresh(i.id); toast(t('info.retryOk')); } catch (e) { toast(t('show.error', { e: errText(e) })); }
          await loadShows(); if (sheet.isConnected) openShowInfo(i.id);
        } }, ic('refresh', 14), t('info.retry')),
        SET.discoverOn !== false ? h('button', { class: 'btn sec sm', onclick: () => { closeOverlay(); go({ name: 'discover', q: i.title }); } }, ic('search', 14), t('info.findNew')) : null)) : null,
    loginSection(i),
    h('label', { class: 'set-check' }, auto, t('info.auto')),
    i.subscribed ? h('label', { class: 'set-check' }, notif, t('info.notify')) : null,
    i.subscribed ? h('div', { class: 'fld', style: 'margin-top:10px' }, h('label', null, t('info.keepN')), keepN) : null,
    i.subscribed ? h('div', { class: 'fld', style: 'margin-top:10px' }, h('label', null, t('aq.label')), aq) : null,
    i.subscribed ? h('div', { class: 'fld', style: 'margin-top:10px' }, h('label', null, t('grp.title')), grp) : null,
    h('div', { class: 'btns end' },
      // left: unsubscribe and (if there are manual changes) reset; right: cancel and save
      h('div', { class: 'btns-left' },
      i.subscribed ? h('button', { class: 'btn sec', onclick: async () => {
        if (!(await unsubscribe(i.id, i.title))) return;
        closeOverlay(); if (state.route && ['shows', 'show'].includes(state.route.name)) rerender();
      } }, t('info.unsub')) : null,
      i.edited ? h('button', { class: 'btn sec', onclick: async (ev) => {
        ev.target.disabled = true;
        try { await api.shows.resetInfo(i.id); closeOverlay(); await loadShows(); updateBadges(); toast(t('info.resetDone')); if (state.route && ['shows', 'show'].includes(state.route.name)) rerender(); }
        catch (e) { ev.target.disabled = false; toast(t('show.error', { e: errText(e) })); }
      } }, t('info.reset')) : null),
      h('button', { class: 'btn sec', onclick: closeOverlay }, t('info.cancel')), h('button', { class: 'btn', onclick: save }, t('info.save'))));
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) closeOverlay(); } }, sheet));
}

// Login of a private feed in the info window (see auth.rs): with a login its user name and the buttons 'Change' and 'Remove', otherwise
// the link 'This feed needs a login'. Saving a login loads the feed again with it right away (and reports a refused login).
function loginSection(i) {
  const box = h('div', { class: 'feed-login' });
  const paint = (editing) => {
    if (!editing) {
      box.replaceChildren(i.auth_user
        ? h('div', { class: 'login-row' }, ic('lock', 14), h('span', null, t('auth.as', { u: i.auth_user })),
          h('button', { class: 'btn sec sm', onclick: () => paint(true) }, t('auth.change')),
          h('button', { class: 'btn sec sm', onclick: async () => { await api.auth.set(i.id, '', ''); i.auth_user = null; loadPrivateShows(); paint(false); toast(t('auth.removed')); } }, t('auth.remove')))
        : h('button', { class: 'link-btn', onclick: () => paint(true) }, ic('lock', 13), ' ', t('auth.private')));
      return;
    }
    const user = h('input', { class: 'inp', type: 'text', value: i.auth_user || '', autocomplete: 'username', spellcheck: 'false' });
    const pass = h('input', { class: 'inp', type: 'password', autocomplete: 'current-password' });
    const msg = h('div', { class: 'ro err' });
    const save = h('button', { class: 'btn sm', onclick: async () => {
      if (!user.value.trim()) { user.focus(); return; }
      save.disabled = true; msg.textContent = t('disc.loadShow');
      const r = await api.auth.set(i.id, user.value.trim(), pass.value).catch((e) => ({ error: errText(e) }));
      i.auth_user = user.value.trim(); loadPrivateShows();
      if (r && r.error) { save.disabled = false; msg.textContent = r.error.startsWith('AUTH_') ? t('auth.failed') : t('show.error', { e: r.error }); return; }
      toast(t('auth.saved')); paint(false);
    } }, t('info.save'));
    box.replaceChildren(h('div', { class: 'set-hint flat' }, ic('lock', 14), ' ', t('auth.hint')),
      h('div', { class: 'two' }, h('div', { class: 'fld' }, h('label', null, t('auth.user')), user), h('div', { class: 'fld' }, h('label', null, t('auth.pass')), pass)),
      msg, h('div', { class: 'btns' }, h('button', { class: 'btn sec sm', onclick: () => paint(false) }, t('info.cancel')), save));
    user.focus();
  };
  paint(false);
  return box;
}

// Statistics window (listening time, episodes/podcasts heard, top 5). The calculation happens in the core (stats:get).
/* ================= Statistics ================= */
// Selectable periods (translation key 'stats.<name>')
const STAT_PERIODS = ['7d', '14d', '1m', '6m', '1y', 'all'];
// Duration in hours/minutes (also 0 min)
function fmtDur(sec) {
  const m = Math.round(sec / 60);
  return m >= 60 ? `${Math.floor(m / 60)} ${t('uh')}${m % 60 ? ' ' + (m % 60) + ' ' + t('um') : ''}` : `${m} ${t('um')}`;
}
// Shows the statistics window for the period 'period'; the period is chosen via a drop-down
async function openStats(period = '7d') {
  const d = await api.stats.get(period); if (!d) return;
  closeOverlay();
  const tile = (label, value) => h('div', { class: 'stat' }, h('div', { class: 'sv' }, value), h('div', { class: 'sl' }, label));
  const top = (title, rows) => h('div', { class: 'top5' }, h('h3', null, title), rows.length ? rows.map((r) => h('div', { class: 'tr' },
    h('div', { class: 'tn' }, r.title || r.name), h('div', { class: 'tb' }, h('i', { style: `width:${Math.max(3, (r.seconds / rows[0].seconds) * 100)}%` })), h('div', { class: 'tv' }, fmtDur(r.seconds)))) : h('div', { class: 'ro' }, '–'));
  const sheet = h('div', { class: 'sheet stats' },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
    h('h2', null, t('stats.title')),
    h('select', { class: 'sel period', onchange: (ev) => openStats(ev.target.value) }, STAT_PERIODS.map((k) => h('option', { value: k, ...(k === period ? { selected: '' } : {}) }, t('stats.' + k)))),
    h('div', { class: 'stat-grid' }, tile(t('stats.time'), fmtDur(d.seconds)), tile(t('stats.avg'), fmtDur(d.avg)), tile(t('stats.eps'), numFmt.format(d.episodes)), tile(t('stats.pods'), numFmt.format(d.podcasts))),
    d.seconds > 0 ? [top(t('stats.topShows'), d.topShows), top(t('stats.topCats'), d.topCats)] : h('div', { class: 'ro center' }, t('stats.none')),
    h('div', { class: 'set-ver' }, t('stats.note')));
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) closeOverlay(); } }, sheet));
}
$('#btn-stats').onclick = () => openStats('7d');

/* ================= Review of the year ================= */
// The review of a year can be seen from 15 December to 15 January (in January the one of the year before) - only with statistics on,
// as it is made from them. reviewYear() is that year, or null outside the season.
function reviewYear(now = new Date()) {
  const m = now.getMonth(), d = now.getDate();
  return m === 11 && d >= 15 ? now.getFullYear() : m === 0 && d <= 15 ? now.getFullYear() - 1 : null;
}
// Loads the review (state.review): null outside its season, with statistics off, when the user hid it for this year or without listening
// in that year. Its entry in the sidebar (and the menu on macOS) appears or disappears accordingly. Runs after the start, every hour (the
// season begins and ends at midnight) and when the statistics or the setting change.
async function loadReview() {
  const y = reviewYear();
  let d = null;
  if (y && SET.stats !== false && SET.reviewHide !== y) { try { d = await api.stats.review(y); } catch { d = null; } }
  const had = !!state.review; state.review = d;
  if (had !== !!d) { buildNav(); highlightNav(); updateBadges(); updateMenu(); }
  if (!d && state.route && state.route.name === 'review') go({ name: startView() }, { replace: true });
}
// The view 'Year in review': listening time (compared with the year before), episodes, podcasts, days with listening, the longest run of
// days in a row and new subscriptions; the podcast of the year and the top 5; the year by months and by weekdays; the record day, the
// categories, the episode heard longest and the first episode of the year. At the bottom it can be hidden for this year (the settings
// show it again).
async function reviewView() {
  const page = h('div', { class: 'page review' }); main.append(page);
  const d = state.review;
  if (!d) { page.append(h('div', { class: 'empty' }, t('stats.none'))); return; }
  const fmt = (o) => new Intl.DateTimeFormat(LOC, o);
  const monthS = (i) => fmt({ month: 'short' }).format(new Date(d.year, i, 1)), monthL = (i) => fmt({ month: 'long' }).format(new Date(d.year, i, 1));
  // (1 January 2024 was a Monday; index 0 = Monday)
  const wdS = (i) => fmt({ weekday: 'short' }).format(new Date(2024, 0, 1 + i)), wdL = (i) => fmt({ weekday: 'long' }).format(new Date(2024, 0, 1 + i));
  const best = (a) => a.indexOf(Math.max(...a));
  const tile = (label, value) => h('div', { class: 'rv-tile' }, h('div', { class: 'rv-v' }, value), h('div', { class: 'rv-l' }, label));
  const bars = (vals, short, long) => {
    const max = Math.max(...vals, 1);
    return h('div', { class: 'rv-bars' }, vals.map((v, i) => h('div', { class: 'rv-bar' + (v === max && v > 0 ? ' top' : ''), title: long(i) + ': ' + fmtDur(v) },
      h('b', null, h('i', { style: `height:${v > 0 ? Math.max(3, (v / max) * 100) : 0}%` })), h('span', null, short(i)))));
  };
  const openShow = (id) => { if (id && state.showById.has(id)) go({ name: 'show', id }); };
  const epCard = (title, e) => h('div', { class: 'rv-card' }, h('h3', null, title),
    h('div', { class: 'rv-ep', title: t('ep.play'), onclick: () => playEpisode(e.id) }, cover(e.image), h('div', null, h('div', { class: 't' }, e.title), h('div', { class: 'a' }, e.show || ''))));
  const pct = d.prevYear > 0 ? Math.round(((d.seconds - d.prevYear) / d.prevYear) * 100) : null;
  const cmp = pct === null ? '' : t(pct >= 0 ? 'rv.more' : 'rv.less', { p: Math.abs(pct), y: d.year - 1 });
  const fav = d.topShows[0];
  page.append(
    h('div', { class: 'rv-hero' },
      h('div', { class: 'rv-kicker' }, t('nav.review')),
      h('h1', null, t('rv.title', { y: d.year })),
      h('div', { class: 'rv-big' }, fmtDur(d.seconds)),
      h('div', { class: 'rv-hsub' }, [t('rv.timeOf'), cmp].filter(Boolean).join(' · '))),
    h('div', { class: 'rv-tiles' },
      tile(t('stats.eps'), numFmt.format(d.episodes)), tile(t('stats.pods'), numFmt.format(d.podcasts)),
      tile(t('rv.days'), numFmt.format(d.days)), tile(t('rv.streak'), numFmt.format(d.streak)),
      d.newSubs ? tile(t('rv.newSubs'), numFmt.format(d.newSubs)) : null),
    h('div', { class: 'rv-cols' },
      fav ? h('div', { class: 'rv-card' }, h('h3', null, t('rv.topShow')),
        h('div', { class: 'rv-fav', onclick: () => openShow(fav.id) }, cover(fav.image),
          h('div', null, h('div', { class: 't' }, fav.title), h('div', { class: 'rv-note' }, fmtDur(fav.seconds) + ' · ' + t('info.epsCount', { n: fav.eps }))))) : null,
      h('div', { class: 'rv-card' }, h('h3', null, t('rv.top5')),
        d.topShows.map((r, i) => h('div', { class: 'rv-top', onclick: () => openShow(r.id) }, h('span', { class: 'n' }, i + 1), cover(r.image),
          h('span', { class: 'tn' }, r.title), h('span', { class: 'tv' }, fmtDur(r.seconds)))))),
    h('div', { class: 'rv-cols' },
      h('div', { class: 'rv-card' }, h('h3', null, t('rv.months')), bars(d.months, monthS, monthL),
        h('div', { class: 'rv-note' }, t('rv.bestMonth', { m: monthL(best(d.months)) }))),
      h('div', { class: 'rv-card' }, h('h3', null, t('rv.weekdays')), bars(d.weekdays, wdS, wdL),
        h('div', { class: 'rv-note' }, t('rv.bestDay', { d: wdL(best(d.weekdays)) })))),
    h('div', { class: 'rv-cols' },
      d.topDay ? h('div', { class: 'rv-card' }, h('h3', null, t('rv.topDay')),
        h('div', { class: 'rv-v' }, fmt({ dateStyle: 'long' }).format(new Date(d.topDay.day + 'T12:00:00'))), h('div', { class: 'rv-note' }, fmtDur(d.topDay.seconds))) : null,
      d.topCats.length ? h('div', { class: 'rv-card' }, h('h3', null, t('stats.topCats')),
        h('div', { class: 'rv-chips' }, d.topCats.map((c) => h('span', { class: 'rv-chip' }, c.name + ' · ' + fmtDur(c.seconds))))) : null),
    h('div', { class: 'rv-cols' }, d.topEp ? epCard(t('rv.topEp'), d.topEp) : null, d.first ? epCard(t('rv.first'), d.first) : null),
    h('div', { class: 'rv-foot' }, h('span', { class: 'grow' }, t('rv.until')),
      h('button', { class: 'btn sec sm', onclick: async () => { await saveSetting({ reviewHide: d.year }); toast(t('rv.hidden'), 6000); await loadReview(); } }, t('rv.hide'))));
}
// 'Discover' switched on/off in the settings: the sidebar entry (and the entry of the macOS menu) is shown or hidden
function applyDiscoverUI() { buildNav(); highlightNav(); updateBadges(); updateMenu(); }
// Show the statistics button (and the menu entry) only if statistics are enabled in the settings
const applyStatsUI = () => { $('#btn-stats').classList.toggle('hidden', SET.stats === false); updateMenu(); loadReview(); };

/* ================= macOS menu ================= */
// Sends the texts of the menu bar in the UI language to the core (see build_menu in platform.rs), together with the switches for
// Discover and statistics. Called after every change of the language, of these settings and of the skip distances.
function updateMenu() {
  const k = (key) => t('menu.' + key);
  const labels = { about: k('about'), settings: k('settings'), hide: k('hide'), hideOthers: k('hideOthers'), showAll: k('showAll'), quit: k('quit'),
    file: k('file'), addFeed: t('feed.add'), import: t('opml.import'), export: t('opml.export'), refresh: t('refresh.all'), close: k('close'),
    edit: k('edit'), undo: k('undo'), redo: k('redo'), cut: k('cut'), copy: k('copy'), paste: k('paste'), selectAll: k('selectAll'),
    view: k('view'), search: k('search'), stats: t('stats.open'), fullscreen: k('fullscreen'),
    playback: k('playback'), playPause: k('playPause'), back: t('p.back', { n: SET.skipBack }), fwd: t('p.fwd', { n: SET.skipFwd }),
    window: k('window'), minimize: k('minimize'), zoom: k('zoom'), front: k('front'),
    // (the menu of the tray icon and the mini player, since 3.5.0)
    trayShow: t('tray.show'), trayPlay: t('tray.play'), trayPause: t('tray.pause'), trayIdle: t('tray.idle'), mini: t('mini.open') };
  for (const v of ['nowplaying', 'home', 'discover', 'shows', 'latest', 'playlists', 'saved', 'favorites', 'bookmarks', 'downloads', 'history', 'transcripts', 'review']) labels[v] = t('nav.' + v);
  labels.help = k('help'); labels.helpItem = t('help.item');
  api.setMenu({ labels, discoverOn: viewOn('discover'), homeOn: viewOn('home'), historyOn: viewOn('history'), stats: SET.stats !== false, review: !!state.review });
}
// Window 'About AUTEVICO Mediaverse Podcasts' (menu on macOS, version line of the settings): the app icon (icon.svg), name, version, description
function openAbout() {
  closeOverlay();
  const logo = h('img', { class: 'about-icon', alt: '', src: 'icon.svg' });
  const back = h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target === back) closeOverlay(); } },
    h('div', { class: 'sheet about', role: 'dialog' },
      h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
      logo, h('div', { class: 'about-suite' }, 'AUTEVICO Mediaverse'), h('h2', null, 'Podcasts'), h('div', { class: 'about-ver' }, t('about.version', { v: SET.version || '' })),
      h('div', { class: 'about-desc' }, t('about.desc')), h('div', { class: 'about-copy' }, '© ' + new Date().getFullYear() + ' AUTEVICO · GNU GPL v3')));
  overlay.append(back);
}
// Commands of the menu, the Dock menu (macOS), the taskbar buttons (Windows) and the keyboard shortcuts: they do the same as the
// matching buttons
function menuCommand(c) {
  if (c.startsWith('nav:')) { closeOverlay(); go({ name: c.slice(4) }); return; }
  const run = {
    settings: openSettings, about: openAbout, help: () => openHelp(), addFeed: openAddFeed, import: startImport, export: openExportDialog, refresh: () => api.shows.refresh(null),
    search: () => { searchInput.focus(); searchInput.select(); }, stats: () => openStats('7d'),
    playPause: togglePlay, back: () => seekBy(-SET.skipBack), fwd: () => seekBy(SET.skipFwd), mini: toggleMini,
  }[c];
  if (run) run();
}
api.on('menu:cmd', menuCommand);
// Windows and Linux have no menu bar: the shortcuts of the macOS menu work there with Ctrl - Ctrl+F search, Ctrl+, settings,
// Ctrl+N add feed, Ctrl+R or F5 refresh all, Ctrl+1...7 the views (as in the menu, without the views that are switched off),
// Ctrl+Left/Right skip (not inside text fields, where these keys move the cursor by words)
if (api.platform !== 'darwin') document.addEventListener('keydown', (e) => {
  if (e.key === 'F5' && !e.ctrlKey && !e.altKey) { e.preventDefault(); menuCommand('refresh'); return; }
  if (e.key === 'F1') { e.preventDefault(); menuCommand('help'); return; }
  if (!e.ctrlKey || e.altKey || e.metaKey) return;
  const inText = /INPUT|TEXTAREA/.test(document.activeElement.tagName) && !['range', 'checkbox'].includes(document.activeElement.type);
  const views = fixedViews().map((n) => n.id);
  const k = e.key.toLowerCase();
  let c = { f: 'search', ',': 'settings', n: 'addFeed', r: 'refresh' }[k];
  if (k === 'm' && e.shiftKey) c = 'mini'; // (Ctrl+Shift+M: the mini player)
  if (!c && /^[1-9]$/.test(k) && views[+k - 1]) c = 'nav:' + views[+k - 1];
  if (!c && !inText && e.key === 'ArrowLeft') c = 'back';
  if (!c && !inText && e.key === 'ArrowRight') c = 'fwd';
  if (c) { e.preventDefault(); menuCommand(c); }
});

// Reports the playback state to the core: it keeps the computer awake while playing and knows the current episode (for the
// synchronisation and the clean-up). The controls of the system (media keys, Control Center on macOS, media overlay on Windows, MPRIS on
// Linux) come from the Media Session of the WebView (see navigator.mediaSession in the player section).
function reportPlaying() {
  // (title: for the menu of the tray icon, since 3.5.0)
  api.setPlaying({ playing: !!state.ep && !media.paused, hasEpisode: !!state.ep, id: state.ep && !state.ep.live ? state.ep.id : 0, title: state.ep ? state.ep.title || '' : '' });
}

/* ================= Mini player (since 3.5.0) ================= */
// The main window as a small player in front of all other windows (see set_mini in platform.rs): only the player bar is shown (class
// 'mini' on <html>, see styles.css), in two rows - the episode with its progress, below it the buttons and the way back. Desktop only.
const miniBtn = $('#p-mini');
if (MOBILE) miniBtn.classList.add('hidden');
function paintMini() {
  const on = !!state.mini;
  document.documentElement.classList.toggle('mini', on);
  setIcon(miniBtn, on ? 'full' : 'mini', 20);
  miniBtn.dataset.title = on ? 'mini.close' : 'mini.open';
  miniBtn.title = t(miniBtn.dataset.title);
  miniBtn.setAttribute('aria-pressed', String(on));
}
async function toggleMini() {
  if (MOBILE) return;
  const want = !state.mini;
  // (windows and the side panel do not fit into the small window)
  if (want) { closeOverlay(); closePanel(); }
  state.mini = await api.setMini(want);
  paintMini();
}
miniBtn.onclick = toggleMini;
paintMini();

// Settings: SET mirrors the settings from the core (settings.json); saveSetting() stores changes there
/* ================= Settings ================= */
// Selection values of the skip distances (seconds) and update intervals
const SKIP_OPTS = [5, 10, 15, 30, 45, 60, 90, 120];
const INTERVAL_KEYS = ['never', '1h', '6h', '12h', '1d', '1w'];
// Hint under the setting 'Podping' (since 3.5.4): what it does and the state of the connection (connected / not connected, the last
// podcast updated by it)
const podpingHint = h('div', { class: 'set-hint' });
async function paintPodping() {
  const st = await api.podping.status().catch(() => null);
  let text = t('set.podpingHint');
  if (st && st.on) text += ' ' + (st.connected ? t('pp.connected') : t('pp.offline')) + (st.lastTitle ? ' · ' + t('pp.last', { s: st.lastTitle, t: fmtDayTime(st.lastHit).t }) : '');
  podpingHint.textContent = text;
}
// Periods of the 'Latest episodes' view (see latest_range_ms in settings.rs)
const LATEST_KEYS = ['refresh', '24h', '48h', '7d', '14d', '1m', 'all'];
// Current settings (initial values, overwritten with the stored ones at startup)
let SET = { dlParallel: 1, downloadDir: '', stats: true, skipBack: 15, skipFwd: 30, lang: 'auto', theme: 'auto', interval: '1d', onStart: true, autoDeleteDl: false, discoverOn: true, latestRange: '7d', confirmUnsub: true, systemLangs: [] };
// Color schemes; 'petrol' (the colors of the app icon) is the default
const ACCENT_KEYS = ['petrol', 'red', 'orange', 'green', 'blue', 'purple', 'pink', 'gray'];
// Color scheme: sets data-accent on the <html> element; the matching colors are in styles.css
function applyAccent() { document.documentElement.dataset.accent = ACCENT_KEYS.includes(SET.accent) ? SET.accent : 'petrol'; }
// Applies the language: choose dictionary (system language or fixed choice), relabel fixed texts, skip buttons, sidebar etc.
function applyLang() {
  setLang(SET.lang === 'auto' ? systemLang(SET.systemLangs) : SET.lang);
  applyStatic();
  el.speed.textContent = fmtSpeed(state.speed);
  updateSkipUI();
  updateNowPlaying();
  applyStatsUI(); applyDiscoverUI(); // (applyDiscoverUI also rebuilds the sidebar)
  syncSearchField(); paintSearchOpts();
  updateShortcuts();
  $('#refresh-state').textContent = '';
}
// Stores a change in the core and adopts the confirmed values
async function saveSetting(patch) { SET = { ...SET, ...(await api.settings.set(patch)) }; }
// Settings window with six tabs; changes take effect immediately:
//   Interface: language, appearance (system/light/dark), button color, the views 'Recommendations' (with or without podcasts from outside
//              the subscriptions), 'Discover' and 'History' on/off, the review of the year (only in its season), the view at program start
//   Podcasts:  update interval, period of 'Latest episodes', update at startup, ask before unsubscribing, the podcast directories (Apple,
//              Podcast Index or both), the podcasts hidden from 'Discover' and the recommendations (reset button, only while one of them is on
//              and there are any)
//   Downloads: download folder and parallelism, delete downloads after playing
//   Notifications: new episodes, finished downloads, next episode starts (plus a hint on the per-podcast switch in the info window)
//   Sync:      synchronisation across devices (see syncSection) and with podcast apps such as AntennaPod (see gpodderSection)
//   Other:     skip distances, output device, statistics, update notice
// Tab 'Keyboard' of the settings (not on phones and tablets): the keys of the player actions. A click on a key records the next
// combination (Escape cancels, Backspace/Delete removes the key); a combination used by another action moves to this one.
function keysSection() {
  const list = h('div', { class: 'keys-list' });
  const save = async (keys) => { await saveSetting({ keys }); paint(); };
  const record = (id, btn) => {
    keyRecording = true; btn.classList.add('rec'); btn.textContent = t('keys.press');
    const stop = () => { keyRecording = false; document.removeEventListener('keydown', onKey, true); btn.removeEventListener('blur', cancel); };
    const cancel = () => { stop(); paint(); };
    const onKey = (e) => {
      e.preventDefault(); e.stopImmediatePropagation();
      if (e.key === 'Escape') { cancel(); return; }
      const keys = { ...(SET.keys || {}) };
      if (e.key === 'Backspace' || e.key === 'Delete') { stop(); keys[id] = ''; save(keys); return; }
      const combo = comboOf(e); if (!combo) return;
      if (KEY_RESERVED.test(combo)) { toast(t('keys.reserved', { k: keyLabel(combo) })); return; }
      stop();
      for (const [other] of KEY_ACTIONS) if (other !== id && keyOf(other) === combo) { keys[other] = ''; toast(t('keys.moved', { k: keyLabel(combo), a: t('keys.a.' + other) })); }
      keys[id] = combo; save(keys);
    };
    document.addEventListener('keydown', onKey, true);
    btn.addEventListener('blur', cancel);
  };
  const paint = () => list.replaceChildren(...KEY_ACTIONS.map(([id]) => {
    const b = h('button', { class: 'key-btn' + (keyOf(id) ? '' : ' none'), onclick: (ev) => record(id, ev.currentTarget) }, keyLabel(keyOf(id)));
    return h('div', { class: 'set-row' }, h('label', { class: 'set-l' }, t('keys.a.' + id)), b);
  }));
  paint();
  return h('div', null,
    h('div', { class: 'set-hint flat' }, t('keys.hint')),
    list,
    h('div', { class: 'set-act' }, h('button', { class: 'btn sec', onclick: () => save({}) }, t('keys.reset'))));
}

// Backup and restore (tab 'Backup' of the settings, see backup.rs). A backup holds subscriptions, listening progress, Up next, playlists,
// bookmarks, statistics and settings - no downloaded episodes, no passwords. Restoring replaces all of that; afterwards the UI loads anew.
const bkErr = (e) => { const m = errText(e); return m === 'BAD_BACKUP' ? t('bk.bad') : m === 'NEWER_BACKUP' ? t('bk.newer') : m; };
const fmtDateTime = (ms) => new Date(ms).toLocaleString(LOC, { dateStyle: 'medium', timeStyle: 'short' });
// Reads a backup (load = function that asks the core for its description), asks for confirmation and restores it
async function restoreBackup(load) {
  let meta;
  try { meta = await load(); } catch (e) { toast(bkErr(e), 5000); return; }
  if (!meta) return;
  const text = t('bk.confirmText', { date: fmtDateTime(meta.created), device: meta.device || '?', n: meta.shows || 0, app: meta.app || '?' });
  if (!(await askConfirm(t('bk.confirmTitle'), text, t('bk.restore')))) { api.backup.cancel(); return; }
  // The playing episode is stopped and its position saved now - after the restore its id may belong to another episode
  media.pause(); saveProgress(true); flushListen();
  state.ep = null; media.removeAttribute('src');
  try { localStorage.removeItem('lastEp'); } catch {}
  toast(t('bk.restoring'), 30000);
  try { await api.backup.restore(); } catch (e) { toast(bkErr(e), 5000); return; }
  try { sessionStorage.setItem('bkRestored', '1'); } catch {}
  location.reload();
}
async function backupSection() {
  const listBox = h('div', { class: 'bk-list' });
  const paint = async () => {
    let info = { list: [] };
    try { info = await api.backup.list(); } catch {}
    listBox.replaceChildren(...(info.list.length ? info.list.map((b) => h('div', { class: 'bk-row' },
      h('div', { class: 'bk-t' }, h('b', null, fmtDateTime(b.created)),
        h('span', { class: 'muted' }, fmtBytes(b.size) + ' · ' + (b.name.includes('-auto-') ? t('bk.autoOne') : t('bk.manualOne')))),
      h('button', { class: 'btn sec', onclick: () => restoreBackup(() => api.backup.open(b.name)) }, t('bk.restore'))))
      : [h('div', { class: 'set-hint flat' }, t('bk.none'))]));
  };
  await paint();
  const make = async (ev) => {
    const b = ev.currentTarget; b.disabled = true;
    toast(t('bk.creating'), 30000);
    try {
      const r = await api.backup.save(t('bk.create'));
      if (r) toast(r.folder ? t('bk.savedFiles', { name: r.name }) : t('bk.saved', { name: r.name }), 5000); else toast(t('bk.cancelled'));
    } catch (e) { toast(bkErr(e), 5000); }
    b.disabled = false; paint();
  };
  return h('div', null,
    h('div', { class: 'set-hint flat' }, t('bk.hint')),
    h('div', { class: 'set-act' },
      h('button', { class: 'btn', onclick: make }, t('bk.create')),
      h('button', { class: 'btn sec', onclick: () => restoreBackup(() => api.backup.pick()) }, t('bk.fromFile'))),
    api.platform === 'ios' ? h('div', { class: 'set-hint' }, t('bk.iosFiles')) : null,
    h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.autoBackup === true ? { checked: '' } : {}), onchange: async (ev) => {
      await saveSetting({ autoBackup: ev.target.checked });
      // (switched on: the first backup right away, if none is there yet)
      if (ev.target.checked) { try { const l = await api.backup.list(); if (!l.list.some((x) => x.name.includes('-auto-'))) { await api.backup.now(); paint(); } } catch {} }
    } }), t('bk.auto')),
    h('div', { class: 'set-hint' }, t('bk.autoHint', { n: 5 })),
    h('h3', { class: 'set-h' }, t('bk.saved2')),
    listBox,
    MOBILE ? null : h('div', { class: 'set-act' }, h('button', { class: 'link-btn', onclick: () => api.backup.openFolder() }, t('bk.openFolder'))));
}

// Open tab of the settings window ('ui' = interface, 'pod' = podcasts, 'dl' = downloads, 'notify' = notifications, 'sync' = synchronisation,
// 'backup' = backup and restore, 'keys' = keyboard shortcuts, 'misc' = other)
let settingsTab = 'ui';
async function openSettings() {
  const hiddenN = await api.discover.blockedCount(); // podcasts the user excluded from 'Discover'
  closeOverlay();
  paintPodping();
  const sel = (value, options, onchange) => {
    const s = h('select', { class: 'sel', onchange: (ev) => onchange(ev.target.value) }, options.map(([v, label]) => h('option', { value: v, ...(String(v) === String(value) ? { selected: '' } : {}) }, label)));
    return s;
  };
  const sysName = I18N[systemLang(SET.systemLangs)]._name;
  const row = (label, ctl) => h('div', { class: 'set-row' }, h('label', { class: 'set-l' }, label), ctl);
  const seg = h('div', { class: 'seg' }, [['auto', 'set.themeAuto'], ['light', 'set.themeLight'], ['dark', 'set.themeDark']].map(([v, k]) =>
    h('button', { class: v === SET.theme ? 'on' : '', onclick: async () => { await saveSetting({ theme: v }); openSettings(); } }, t(k))));
  // The settings are divided into tabs; settingsTab remembers the open tab (the window is rebuilt after many changes)
  const panel = (id, ...kids) => h('div', { class: 'set-panel' + (settingsTab === id ? '' : ' hidden'), 'data-tab': id, id: 'set-panel-' + id, role: 'tabpanel', 'aria-labelledby': 'set-tab-' + id }, kids);
  const tabBar = h('div', { class: 'tabs', role: 'tablist' }, [['ui', 'set.tabUi'], ['pod', 'set.tabPodcasts'], ['dl', 'nav.downloads'], ['notify', 'set.notify'], ['sync', 'set.sync'], ['backup', 'bk.tab'], ['a11y', 'a11y.tab'], ...(MOBILE ? [] : [['tr', 'ltr.tab'], ['keys', 'keys.tab']]), ['misc', 'set.tabMisc']].map(([id, key]) =>
    // (aria-selected/aria-controls: screen readers name the chosen tab; only it can be reached with Tab, the arrow keys choose another)
    h('button', { class: settingsTab === id ? 'on' : '', role: 'tab', id: 'set-tab-' + id, 'aria-controls': 'set-panel-' + id, 'aria-selected': String(settingsTab === id), tabindex: settingsTab === id ? '0' : '-1', onclick: (ev) => {
      settingsTab = id;
      tabBar.querySelectorAll('button').forEach((x) => { const on = x === ev.currentTarget; x.classList.toggle('on', on); x.setAttribute('aria-selected', String(on)); x.tabIndex = on ? 0 : -1; });
      sheet.querySelectorAll('.set-panel').forEach((p) => p.classList.toggle('hidden', p.dataset.tab !== id));
    } }, t(key))));
  const sheet = h('div', { class: 'sheet set', role: 'dialog' },
    h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
    h('h2', null, t('set.title')),
    tabBar,
    // Tab 'Interface': language, appearance, button color
    panel('ui',
      row(t('set.lang'), sel(SET.lang, [['auto', t('set.langAuto', { l: sysName })], ...LANG_ORDER.map((c) => [c, I18N[c]._name])], async (v) => { await saveSetting({ lang: v }); applyLang(); rerender(); openSettings(); })),
      row(t('set.theme'), seg),
      row(t('set.accent'), h('div', { class: 'swatches' }, ACCENT_KEYS.map((k) => h('button', { class: 'sw' + (k === SET.accent ? ' on' : ''), 'data-accent': k, title: t('acc.' + k), 'aria-label': t('acc.' + k), onclick: async () => { await saveSetting({ accent: k, accentChosen: true }); applyAccent(); openSettings(); } })))),
      // Views: 'Recommendations' (below it, indented: also podcasts from outside the subscriptions - only while the view is on) and 'Discover'
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(viewOn('home') ? { checked: '' } : {}), onchange: async (ev) => {
        await saveSetting({ homeOn: ev.target.checked }); applyDiscoverUI();
        if (state.route && !viewOn(state.route.name)) go({ name: startView() }, { replace: true });
        openSettings();
      } }), t('set.homeOn')),
      h('label', { class: 'set-check sub' + (viewOn('home') ? '' : ' off') }, h('input', { type: 'checkbox', ...(SET.recExternal !== false ? { checked: '' } : {}), ...(viewOn('home') ? {} : { disabled: '' }), onchange: async (ev) => {
        await saveSetting({ recExternal: ev.target.checked });
        if (state.route && state.route.name === 'home') rerender();
        openSettings();
      } }), t('set.recExternal')),
      // podroll: the podcasts that podcasts recommend in their feeds (show page and start page)
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.podroll !== false ? { checked: '' } : {}), onchange: async (ev) => {
        await saveSetting({ podroll: ev.target.checked });
        if (state.route && (state.route.name === 'home' || state.route.name === 'show')) rerender();
        openSettings();
      } }), t('set.podroll')),
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(viewOn('discover') ? { checked: '' } : {}), onchange: async (ev) => {
        await saveSetting({ discoverOn: ev.target.checked }); applyDiscoverUI();
        if (state.route && !viewOn(state.route.name)) go({ name: startView() }, { replace: true });
        openSettings();
      } }), t('set.discover')),
      // 'History' (on by default)
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(viewOn('history') ? { checked: '' } : {}), onchange: async (ev) => {
        await saveSetting({ historyOn: ev.target.checked }); applyDiscoverUI();
        if (state.route && !viewOn(state.route.name)) go({ name: startView() }, { replace: true });
        openSettings();
      } }), t('set.historyOn')),
      // The review of the year: only in its season and with statistics on; unchecked = hidden for this year
      reviewYear() && SET.stats !== false ? h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.reviewHide !== reviewYear() ? { checked: '' } : {}), onchange: async (ev) => {
        await saveSetting({ reviewHide: ev.target.checked ? 0 : reviewYear() }); await loadReview();
        openSettings();
      } }), t('set.review', { y: reviewYear() })) : null,
      // The icon in the system tray / menu bar (since 3.5.0, desktop only; on by default) and, below it (Windows/Linux, only while the
      // icon is on), whether closing the window keeps the program running there - macOS always only hides the window
      MOBILE ? null : h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.tray !== false ? { checked: '' } : {}), onchange: async (ev) => {
        await saveSetting({ tray: ev.target.checked }); openSettings();
      } }), t(api.platform === 'darwin' ? 'tray.onMac' : 'tray.on')),
      MOBILE || api.platform === 'darwin' ? null : h('label', { class: 'set-check sub' + (SET.tray !== false ? '' : ' off') }, h('input', { type: 'checkbox', ...(SET.closeToTray ? { checked: '' } : {}), ...(SET.tray !== false ? {} : { disabled: '' }), onchange: (ev) => saveSetting({ closeToTray: ev.target.checked }) }), t('tray.close')),
      // View at program start (the views that are switched on)
      row(t('set.startView'), sel(viewOn(SET.startView || 'shows') ? SET.startView || 'shows' : 'shows', fixedViews().map((n) => [n.id, t(n.label)]), (v) => saveSetting({ startView: v })))),
    // Tab 'Podcasts': update interval, period of 'Latest episodes', update at startup, ask before unsubscribing, hidden podcasts (reset only while 'Discover' or the outside recommendations are on and there are any)
    panel('pod',
      row(t('set.upd'), sel(SET.interval, INTERVAL_KEYS.map((k) => [k, t('set.upd' + k[0].toUpperCase() + k.slice(1))]), (v) => saveSetting({ interval: v }))),
      row(t('set.latest'), sel(SET.latestRange || '7d', LATEST_KEYS.map((k) => [k, t('set.lat.' + k)]), async (v) => { await saveSetting({ latestRange: v }); if (state.route && state.route.name === 'latest') rerender(); })),
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.onStart ? { checked: '' } : {}), onchange: (ev) => saveSetting({ onStart: ev.target.checked }) }), t('set.onStart')),
      // Podping (since 3.5.4, see podping.rs): new episodes at once; the state of the connection below
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.podping !== false ? { checked: '' } : {}), onchange: async (ev) => {
        await saveSetting({ podping: ev.target.checked }); setTimeout(paintPodping, 3000);
      } }), t('set.podping')),
      podpingHint,
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.confirmUnsub !== false ? { checked: '' } : {}), onchange: (ev) => saveSetting({ confirmUnsub: ev.target.checked }) }), t('set.confirmUnsub')),
      // Putting new episodes into 'Up next' by themselves (since 3.4.0; which podcasts do it is chosen per podcast): highest size of
      // 'Up next' and whether those episodes are downloaded too
      h('div', { class: 'set-h' }, t('nav.queue')),
      row(t('aq.max'), sel(String(SET.queueMax ?? 50), [['0', t('aq.noMax')], ...QUEUE_MAX.map((n) => [String(n), t('aq.maxN', { n })])], (v) => saveSetting({ queueMax: +v }))),
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.queueDl === true ? { checked: '' } : {}), onchange: (ev) => saveSetting({ queueDl: ev.target.checked }) }), t('aq.dl')),
      h('div', { class: 'set-hint flat' }, t('aq.hint')),
      // Podcast directories of 'Discover' and the recommendations (Podcast Index only if this version has its key)
      row(t('set.dirSource'), SET.piAvailable ? sel(SET.dirSource || 'both', [['both', t('set.dirBoth')], ['apple', 'Apple Podcasts'], ['pi', 'Podcast Index']], async (v) => { await saveSetting({ dirSource: v }); if (state.route && ['discover', 'home'].includes(state.route.name)) rerender(); })
        : h('span', { class: 'set-desc', style: 'margin:0' }, t('set.dirNoPi'))),
      hiddenN && (viewOn('discover') || (viewOn('home') && SET.recExternal !== false)) ? row(t('set.hidden', { n: hiddenN }), h('button', { class: 'btn sec sm', onclick: async () => { await api.discover.unblockAll(); openSettings(); } }, t('flt.reset'))) : null,
      // Playback (since 3.1.0; all off by default except the rewind after a pause): sound processing (see the section 'Sound'), the
      // rewind after a pause and the fade of the sleep timer (with the shake detection on Android)
      h('div', { class: 'set-h' }, t('set.playback')),
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.audioLevel === true ? { checked: '' } : {}), onchange: async (ev) => { await saveSetting({ audioLevel: ev.target.checked }); soundApply(); } }), t('set.audioLevel')),
      h('div', { class: 'set-hint flat' }, t('set.audioLevelHint')),
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.voiceBoost === true ? { checked: '' } : {}), onchange: async (ev) => { await saveSetting({ voiceBoost: ev.target.checked }); soundApply(); } }), t('set.voiceBoost')),
      h('div', { class: 'set-hint flat' }, t('set.voiceBoostHint')),
      // equalizer (since 3.5.1): preset and the five bands (a moved slider makes the curve the own one)
      eqSection(row, sel),
      // (since 3.5.4: rewind a little after a pause, see REWIND_STEPS)
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.autoRewind !== false ? { checked: '' } : {}), onchange: (ev) => saveSetting({ autoRewind: ev.target.checked }) }), t('set.autoRewind')),
      h('div', { class: 'set-hint flat' }, t('set.autoRewindHint')),
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.sleepFade === true ? { checked: '' } : {}), onchange: async (ev) => {
        await saveSetting({ sleepFade: ev.target.checked });
        if (typeof state.sleep === 'number') { stopFade(); armSleep(Math.max(0, sleepEnd - Date.now())); } // (a running timer follows the setting)
      } }), t('set.sleepFade', { n: SLEEP_EXTEND })),
      api.platform === 'android' ? h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.sleepShake === true ? { checked: '' } : {}), onchange: async (ev) => { await saveSetting({ sleepShake: ev.target.checked }); shakeWatch(); } }), t('set.sleepShake', { n: SLEEP_EXTEND })) : null,
      // (since 3.5.6, off by default) the automatic sleep timer in a time window, see autoSleep
      ...autoSleepRows(),
      // (since 3.5.6) subtitles of videos and the read-along view made from the transcript: size and place, see 'Subtitles and read-along'
      h('div', { class: 'set-h' }, t('set.subsHead')),
      row(t('set.subSize'), sel(SET.subSize || 'm', [['s', t('set.subS')], ['m', t('set.subM')], ['l', t('set.subL')], ['xl', t('set.subXL')]], async (v) => { await saveSetting({ subSize: v }); subsStyle(); })),
      row(t('set.subPos'), sel(SET.subPos || 'bottom', [['bottom', t('set.subBottom')], ['top', t('set.subTop')]], async (v) => { await saveSetting({ subPos: v }); subsStyle(); })),
      h('div', { class: 'set-hint flat' }, t('set.subsHint'))),
    // Tab 'Downloads': download folder, parallel downloads, download rules (see dlRulesSection)
    panel('dl',
      row(t('set.dlDir'), h('div', { class: 'dirctl' },
        h('span', { class: 'dirp', title: SET.dlDirNow || '' }, SET.downloadDir || t('set.dlDefault')),
        h('button', { class: 'btn sec sm', onclick: async () => {
          const r = await api.settings.pickDir(t('set.dlDir'));
          if (r && r.error) toast(t('set.dlErr'));
          else if (r && r.settings) { SET = { ...SET, ...r.settings }; openSettings(); }
        } }, t('set.dlChoose')),
        SET.downloadDir ? h('button', { class: 'btn sec sm', onclick: async () => { await saveSetting({ downloadDir: '' }); openSettings(); } }, t('flt.reset')) : null)),
      row(t('set.dlPar'), sel(SET.dlParallel, [1, 2, 3, 4, 5].map((n) => [n, String(n)]), (v) => saveSetting({ dlParallel: +v }))),
      // Which version of the media file is played and downloaded if a feed offers several (see alternates.rs)
      row(t('alt.pref'), sel(SET.altPref || 'feed', ['feed', 'small', 'best'].map((k) => [k, t('alt.pref.' + k)]), (v) => saveSetting({ altPref: v }))),
      h('div', { class: 'set-hint' }, t('alt.prefHint')),
      ...(await dlRulesSection(row, sel))),
    // Tab 'Notifications' (see the section 'Notifications'); each podcast can also be switched off in its info window
    panel('notify',
      ...[['notifyNew', 'set.notifyNew'], ['notifyDl', 'set.notifyDl'], ['notifyNext', 'set.notifyNext']].map(([k, key]) =>
        h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET[k] !== false ? { checked: '' } : {}), onchange: (ev) => saveSetting({ [k]: ev.target.checked }) }), t(key))),
      h('div', { class: 'set-hint' }, t('set.notifyHint', { m: t('sm.info').replace(/…$/, '') }))),
    // Tab 'Other': skip distances and statistics
    panel('misc',
      row(t('set.skipBack'), sel(SET.skipBack, SKIP_OPTS.map((n) => [n, t('set.sec', { n })]), async (v) => { await saveSetting({ skipBack: +v }); updateSkipUI(); })),
      row(t('set.skipFwd'), sel(SET.skipFwd, SKIP_OPTS.map((n) => [n, t('set.sec', { n })]), async (v) => { await saveSetting({ skipFwd: +v }); updateSkipUI(); })),
      outputRow(row),
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.stats !== false ? { checked: '' } : {}), onchange: async (ev) => { await saveSetting({ stats: ev.target.checked }); applyStatsUI(); } }), t('set.stats')),
      // Reset the statistics (after a confirmation): the listening log is deleted, statistics and review of the year start from zero
      h('div', { class: 'set-act' }, h('button', { class: 'btn sec', onclick: async () => {
        if (!(await askConfirm(t('set.statsResetTitle'), t('set.statsResetText'), t('set.statsReset')))) return;
        try { await api.stats.reset(); toast(t('set.statsResetDone')); } catch (err) { toast(errText(err)); }
        loadReview();
      } }, t('set.statsReset'))),
      // Transcripts for the search (see trindex.rs)
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.trIndex !== false ? { checked: '' } : {}), onchange: (ev) => saveSetting({ trIndex: ev.target.checked }) }), t('set.trIndex')),
      h('div', { class: 'set-hint' }, t('set.trIndexHint')),
      // (since 3.5.3: a table of contents from the transcript for episodes without chapters, see toc.rs)
      h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.autoToc !== false ? { checked: '' } : {}), onchange: async (ev) => {
        await saveSetting({ autoToc: ev.target.checked });
        for (const c of xcache.values()) { delete c.chapters; delete c.extras; }
        refreshExtras();
      } }), t('set.autoToc')),
      h('div', { class: 'set-hint' }, t('set.autoTocHint')),
      updateSection()),
    // Tab 'Transcripts' (desktop): transcripts made on this device with Whisper
    ...(MOBILE ? [] : [panel('tr', await trSection())]),
    // Tab 'Sync': synchronisation across devices (folder) and with podcast apps (gpodder)
    panel('sync', await syncSection(), await wordpressSection(), await gpodderSection()),
    // Tab 'Backup': backup and restore of all data
    panel('backup', await backupSection()),
    // Tab 'Accessibility': font size, focus ring, contrast, symbols, motion, messages (see a11y.js; all off by default)
    panel('a11y', a11ySection()),
    // Tab 'Keyboard': own keyboard shortcuts of the player (desktop)
    MOBILE ? null : panel('keys', keysSection()),
    h('div', { class: 'set-ver' }, h('button', { class: 'link-btn', title: t('menu.about'), onclick: openAbout }, 'AUTEVICO Mediaverse Podcasts ' + (SET.version || ''))));
  overlay.append(h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target.classList.contains('sheet-back')) closeOverlay(); } }, sheet));
}
// Audio output device (setting in the tab 'Other', kept per device in the browser storage as { id, label }): the media element plays on it
// (setSinkId). Device ids can change (e.g. after an update of the system); a device that is not found by its id is looked for by its name.
// If it is not connected, the system default plays - and when it is connected again (event 'devicechange') it is used again.
let audioSink = null;
try { audioSink = JSON.parse(localStorage.getItem('audioSink') || 'null'); } catch {}
const outputDevices = async () => { try { return (await navigator.mediaDevices.enumerateDevices()).filter((d) => d.kind === 'audiooutput' && d.deviceId !== 'default' && d.deviceId !== 'communications'); } catch { return []; } };
async function applySink() {
  if (typeof media.setSinkId !== 'function') return;
  let id = '';
  if (audioSink && audioSink.id) {
    const list = await outputDevices();
    const d = list.find((x) => x.deviceId === audioSink.id) || list.find((x) => x.label && x.label === audioSink.label);
    if (d) id = d.deviceId;
  }
  if (media.sinkId !== id) { try { await media.setSinkId(id); } catch { /* the device cannot be used: the default plays */ } }
  // (while the sound processing is in use the sound leaves through the AudioContext - it gets the same device, where it can)
  if (sound.ctx && typeof sound.ctx.setSinkId === 'function' && sound.ctx.sinkId !== id) { try { await sound.ctx.setSinkId(id); } catch {} }
}
if (navigator.mediaDevices) navigator.mediaDevices.addEventListener('devicechange', () => { applySink(); if (outputPaint) outputPaint(); });
applySink();
let outputPaint = null;
// Button of the player: menu with the output devices (the chosen one checked)
const outBtn = $('#p-output');
setIcon(outBtn, 'output', 20);
if (typeof media.setSinkId !== 'function') outBtn.classList.add('hidden');
outBtn.onclick = async () => {
  const list = await outputDevices();
  const curId = audioSink ? (list.find((d) => d.deviceId === audioSink.id || (d.label && d.label === audioSink.label)) || {}).deviceId || '' : '';
  const pick = async (d) => {
    audioSink = d ? { id: d.deviceId, label: d.label || '' } : null;
    try { if (audioSink) localStorage.setItem('audioSink', JSON.stringify(audioSink)); else localStorage.removeItem('audioSink'); } catch {}
    await applySink(); if (outputPaint) outputPaint();
  };
  const r = outBtn.getBoundingClientRect();
  const m = popup(r.left, r.top, [
    { label: t('set.outputDefault'), icon: curId ? null : 'check', run: () => pick(null) },
    ...list.map((d) => ({ label: d.label || t('set.outputUnnamed'), icon: d.deviceId === curId ? 'check' : null, run: () => pick(d) })),
  ]);
  m.classList.add('out-menu');
  // (above the button)
  m.style.top = Math.max(8, r.top - m.getBoundingClientRect().height - 6) + 'px';
};
/* ================= Chromecast and AirPlay ================= */
// Chromecast: the core finds the devices in the network (mDNS) and talks to them (see cast.rs); the device itself loads the episode from
// its address in the feed (a download on this computer cannot be reached by the device). AirPlay (macOS only): the WebView of macOS has
// the system's own device picker (webkitShowPlaybackTargetPicker) - the media element then plays on the AirPlay device by itself.
//
// While casting, the player keeps working unchanged: the properties and methods of the media element that the player uses (currentTime,
// duration, paused, play, pause, src, playbackRate, error, networkState, readyState) are replaced on the element itself by ones that work
// on the cast device, and the events the player listens to (play, pause, playing, timeupdate, durationchange, loadedmetadata, ended,
// error, seeking, seeked) are sent by this section. The real events of the (now silent) element are held back meanwhile. When casting
// ends, the replacements are removed and the episode goes on locally where the device stopped.
const cast = {
  on: false, device: null, // device = { id, name } of the running session
  paused: true, time: 0, wall: 0, rate: 1, duration: NaN, // state of the device; time was reported at wall (performance.now())
  url: '', loaded: false, ended: false, err: false, buffering: false,
  pending: null, // a load that is about to be sent: { autoplay } (play() right after setting src makes it start playing)
  ticker: null, devices: [], searching: false,
};
const castBtn = $('#p-cast');
const AIRPLAY = typeof media.webkitShowPlaybackTargetPicker === 'function';
setIcon(castBtn, 'cast', 20);
// Current position on the device: the last reported one, carried forward while it plays
const castNow = () => (cast.paused || cast.buffering ? cast.time : cast.time + ((performance.now() - cast.wall) / 1000) * cast.rate);
const fire = (type) => media.dispatchEvent(new Event(type));
// Real events of the media element are held back while casting (listeners on the element itself in the capture phase run first)
for (const type of ['play', 'pause', 'playing', 'timeupdate', 'durationchange', 'loadedmetadata', 'ended', 'error', 'seeking', 'seeked', 'waiting', 'ratechange']) {
  media.addEventListener(type, (ev) => { if (cast.on && ev.isTrusted) ev.stopImmediatePropagation(); }, true);
}
// Source of an episode on the cast device: always the address from the feed
const castUrl = (e) => (e && e.live ? e.audio_url : fileUrl(e)) || '';
// Sends the episode to the device (start = position, autoplay = start playing at once)
function castLoad(autoplay, start) {
  const e = state.ep; if (!e || !cast.on) return;
  cast.loaded = false; cast.ended = false; cast.err = false; cast.duration = e.duration || NaN;
  cast.time = start; cast.wall = performance.now(); cast.paused = !autoplay; cast.buffering = autoplay;
  const art = e.art_big || e.image_url || e.show_image || ''; // (since 3.5.6 the large cover, if the feed offers one)
  api.cast.cmd('load', { url: cast.url, mime: e.mime || '', title: e.title, show: e.show_title || '', art, start, rate: state.speed, autoplay, duration: e.duration || 0 })
    .catch((err) => toast(t('cast.failed', { e: err.message || err })));
}
// The replacements on the media element (see the top of this section)
const castProps = {
  currentTime: {
    get: () => castNow(),
    set: (v) => {
      v = Math.max(0, +v || 0);
      if (cast.pending) { cast.pending.start = v; return; } // (the load is about to go out: it starts there)
      cast.time = v; cast.wall = performance.now(); fire('seeking');
      api.cast.cmd('seek', v).catch(() => {});
      fire('seeked'); fire('timeupdate');
    },
  },
  duration: { get: () => cast.duration },
  paused: { get: () => cast.paused },
  ended: { get: () => cast.ended },
  error: { get: () => (cast.err ? { code: 2, message: 'cast' } : null) },
  networkState: { get: () => (cast.url ? HTMLMediaElement.NETWORK_IDLE : HTMLMediaElement.NETWORK_NO_SOURCE) },
  readyState: { get: () => (cast.loaded ? HTMLMediaElement.HAVE_ENOUGH_DATA : HTMLMediaElement.HAVE_NOTHING) },
  playbackRate: { get: () => cast.rate, set: (v) => { cast.rate = +v || 1; if (cast.loaded) api.cast.cmd('rate', cast.rate).catch(() => {}); } },
  src: {
    get: () => cast.url,
    // A new source: the load goes out a moment later, so that a play() right after it (see playEpisode) can still make it start playing
    set: () => {
      const e = state.ep;
      cast.url = castUrl(e);
      const start = e && !e.played ? Math.max(0, (e.position || 0) - (e.position > 10 ? 2 : 0)) : 0;
      cast.pending = { autoplay: false, start };
      setTimeout(() => { const p = cast.pending; cast.pending = null; if (p) castLoad(p.autoplay, p.start); }, 0);
    },
  },
  play: {
    value: () => {
      if (cast.pending) { cast.pending.autoplay = true; }
      else if (!cast.loaded || cast.ended || cast.err) castLoad(true, cast.ended ? 0 : castNow());
      else api.cast.cmd('play').catch(() => {});
      if (cast.paused) { cast.paused = false; cast.wall = performance.now(); fire('play'); }
      return Promise.resolve();
    },
  },
  pause: {
    value: () => {
      if (cast.pending) cast.pending.autoplay = false;
      else api.cast.cmd('pause').catch(() => {});
      if (!cast.paused) { cast.time = castNow(); cast.wall = performance.now(); cast.paused = true; fire('pause'); }
    },
  },
};
// Starts casting to a device: the local playback stops, the episode goes on on the device at the same position
async function castStart(d) {
  try {
    toast(t('cast.connecting', { d: d.name }));
    const dev = await api.cast.connect(d.id);
    const wasPlaying = !media.paused, at = media.currentTime || (state.ep && state.ep.position) || 0;
    if (wasPlaying) { state.wantPlay = true; HTMLMediaElement.prototype.pause.call(media); }
    for (const [k, v] of Object.entries(castProps)) Object.defineProperty(media, k, { configurable: true, ...v });
    Object.assign(cast, { on: true, device: dev, paused: true, time: at, wall: performance.now(), rate: state.speed, loaded: false, ended: false, err: false });
    castBtn.classList.add('on');
    document.documentElement.classList.add('casting');
    clearInterval(cast.ticker);
    cast.ticker = setInterval(() => { if (cast.on && !cast.paused) fire('timeupdate'); }, 1000);
    if (state.ep) { cast.url = castUrl(state.ep); castLoad(wasPlaying, at); }
    toast(t('cast.on', { d: dev.name }));
  } catch (err) { toast(t('cast.failed', { e: err.message || err })); }
}
// Ends casting (stop = also stop the device; false if the connection was lost anyway) and goes on locally at the device's position
function castEnd(stop, error) {
  if (!cast.on) return;
  const at = castNow(), wasPlaying = !cast.paused;
  if (wasPlaying) { cast.time = at; cast.paused = true; fire('pause'); }
  cast.on = false;
  clearInterval(cast.ticker);
  if (stop) api.cast.cmd('stop').catch(() => {});
  for (const k of Object.keys(castProps)) delete media[k];
  castBtn.classList.remove('on');
  document.documentElement.classList.remove('casting');
  toast(error ? t('cast.lost', { d: cast.device ? cast.device.name : '' }) : t('cast.off'));
  cast.device = null;
  // local playback at the same position (the source of the element may still be the one of an earlier episode)
  if (!state.ep) return;
  const src = mediaSrc(state.ep);
  if (media.src !== src) { media.src = src; media.playbackRate = state.speed; }
  const go = () => { if (Number.isFinite(media.duration)) media.currentTime = Math.min(at, media.duration); if (wasPlaying) togglePlay(); };
  if (media.readyState >= 1) go(); else media.addEventListener('loadedmetadata', go, { once: true });
}
// State reports of the device (see run in cast.rs)
api.on('cast:status', (s) => {
  if (!cast.on) return;
  if (s.state === 'ENDED') { castEnd(false, !!s.error); return; }
  if (s.state === 'ERROR') { cast.err = true; cast.paused = true; fire('error'); return; }
  if (typeof s.time === 'number') { cast.time = s.time; cast.wall = performance.now(); }
  if (typeof s.rate === 'number' && s.rate > 0) cast.rate = s.rate;
  if (typeof s.duration === 'number' && s.duration > 0 && s.duration !== cast.duration) { cast.duration = s.duration; fire('durationchange'); }
  if (!cast.loaded && (s.state === 'PLAYING' || s.state === 'PAUSED' || s.state === 'BUFFERING')) { cast.loaded = true; fire('loadedmetadata'); }
  cast.buffering = s.state === 'BUFFERING';
  if (s.state === 'PLAYING' && cast.paused) { cast.paused = false; fire('play'); fire('playing'); }
  else if (s.state === 'PLAYING') fire('playing');
  else if (s.state === 'PAUSED' && !cast.paused) { cast.paused = true; fire('pause'); }
  else if (s.state === 'IDLE' && cast.loaded) {
    // the episode has run to its end on the device (other idle reasons: stopped on the device, error)
    const wasPaused = cast.paused;
    cast.paused = true; cast.loaded = false;
    if (s.idle === 'FINISHED') { cast.ended = true; if (!wasPaused) fire('pause'); fire('ended'); }
    else if (s.idle === 'ERROR') { cast.err = true; fire('error'); }
    else if (!wasPaused) fire('pause');
  }
  fire('timeupdate');
});
api.on('cast:devices', (d) => { cast.devices = d.devices || []; cast.searching = !!d.searching; if (castPaint) castPaint(); });
let castPaint = null;
// Button of the player: menu with 'This device', the Chromecast devices found (a search starts when it is opened) and AirPlay on macOS
castBtn.onclick = async () => {
  try { const r = await api.cast.discover(); cast.devices = r.devices || []; cast.searching = r.searching; } catch { /* not available */ }
  const r = castBtn.getBoundingClientRect();
  const paint = () => {
    const items = [
      { label: t('cast.local'), icon: cast.on ? null : 'check', run: () => castEnd(true) },
      ...cast.devices.map((d) => ({ label: d.name, icon: cast.on && cast.device && cast.device.id === d.id ? 'check' : 'cast', run: () => { if (!(cast.on && cast.device.id === d.id)) castStart(d); } })),
    ];
    if (cast.searching) items.push({ label: t('cast.searching'), run: () => {} });
    else if (!cast.devices.length) items.push({ label: t('cast.none'), run: () => {} });
    if (AIRPLAY) items.push('-', { label: t('cast.airplay'), icon: 'airplay', run: () => { if (cast.on) castEnd(true); media.webkitShowPlaybackTargetPicker(); } });
    const m = popup(r.left, r.top, items);
    m.classList.add('out-menu');
    m.style.top = Math.max(8, r.top - m.getBoundingClientRect().height - 6) + 'px';
    return m;
  };
  let m = paint();
  // (the menu is drawn again when the search finds something - as long as it is open)
  castPaint = () => { if (m.isConnected) m = paint(); else castPaint = null; };
};
// AirPlay: the button shows that the episode plays on an AirPlay device
if (AIRPLAY) media.addEventListener('webkitcurrentplaybacktargetiswirelesschanged', () => castBtn.classList.toggle('on', !!media.webkitCurrentPlaybackTargetIsWireless || cast.on));
// A session that still runs after a reload of the UI is ended (the UI has lost its state)
api.cast.active().then((a) => { if (a) api.cast.cmd('stop').catch(() => {}); }).catch(() => {});

/* ================= Android: notification, lock screen, widget, Android Auto; iOS: CarPlay ================= */
// The native part of the Android version (see mobile.rs and src-tauri/android) shows the playing episode in a notification, on the lock
// screen, in the home screen widget and in Android Auto, and keeps the program running while the screen is off. The UI reports the state
// to it; its buttons arrive as 'media:remote'. On iOS (since 3.5.4) the same state goes to CarPlay (carplay.rs, src-tauri/ios/CarPlay):
// its lists use the labels and mark the playing episode, a chosen episode arrives as 'playId'.
if (api.platform === 'android' || api.platform === 'ios') {
  let lastReport = 0;
  const report = (force) => {
    const n = performance.now();
    if (!force && n - lastReport < 5000) return;
    lastReport = n;
    const e = state.ep;
    api.mediaState({
      playing: !!e && !media.paused, id: e ? e.id : 0, title: e ? e.title : '', show: e ? e.show_title || '' : '',
      art: e ? e.art_big || e.image_url || e.show_image || '' : '', position: e ? media.currentTime || 0 : 0,
      duration: e ? (Number.isFinite(media.duration) ? media.duration : e.duration || 0) : 0, rate: state.speed,
      hasNext: state.queueIds.size > 0, skipBack: SET.skipBack, skipFwd: SET.skipFwd,
      labels: { app: 'Podcasts', play: t('ep.play'), pause: t('ep.pause'), back: t('p.back', { n: SET.skipBack }), forward: t('p.fwd', { n: SET.skipFwd }),
        next: t('cast.next'), upNext: t('nav.queue'), continue: t('v.continue'), latest: t('nav.latest'), nothing: t('cast.nothing') },
    }).catch(() => {});
  };
  for (const type of ['play', 'pause', 'ended', 'loadedmetadata', 'seeked', 'ratechange']) media.addEventListener(type, () => report(true));
  // (listening on is offered to Siri, see donate)
  media.addEventListener('play', () => donate('continue'));
  media.addEventListener('timeupdate', () => report(false));
  api.on('data:changed', () => report(true));
  // Buttons of the notification, the lock screen, headsets, the widget and Android Auto
  api.on('media:remote', async (r) => {
    switch (r.action) {
      case 'play': if (media.paused) togglePlay(); else report(true); break;
      case 'pause': if (!media.paused) togglePlay(); else report(true); break;
      case 'toggle': togglePlay(); break;
      case 'back': seekBy(-SET.skipBack); break;
      case 'forward': seekBy(SET.skipFwd); break;
      case 'seek': if (Number.isFinite(media.duration)) media.currentTime = Math.max(0, Math.min(+r.pos || 0, media.duration)); break;
      case 'next': { const next = await api.queue.pop(); if (next) { state.queueIds.delete(next); state.ep = null; await playEpisode(next); } break; }
      case 'playId': if (r.id) { if (state.ep && state.ep.id === r.id) { if (media.paused) togglePlay(); } else await playEpisode(+r.id); } break;
      case 'state': report(true); break;
      // the phone was shaken while the sleep timer runs (see shakeWatch)
      case 'shake': sleepExtend(); break;
      // a quick action of the app icon or a Siri suggestion while the program runs (since 3.5.5, see shortcuts.rs)
      case 'shortcut': api.shortcutTake().catch(() => {}); runShortcut(r.kind); break;
    }
  });
  report(true);
}
// Row 'Output device' of the settings: system default and the devices found; a chosen device that is not connected stays in the list (marked)
// Download rules in the settings (see apply_rules in downloads.rs): delete played downloads (never, at once, after days), number of
// downloads per podcast, storage limit (with the used storage), and for automatic downloads: not over metered connections, only within
// a time window. Below: how many automatic downloads wait and why.
const DL_KEEP = [1, 2, 3, 5, 10, 20], DL_DAYS = [1, 3, 7, 14, 30], DL_GB = [1, 2, 5, 10, 20, 50, 100];
// The rows of the automatic sleep timer in the settings (since 3.5.6): switch, time window, and which timer it starts
function autoSleepRows() {
  const timeInp = (k) => h('input', { class: 'inp sm time', type: 'time', value: SET[k] || '', ...(SET.autoSleep ? {} : { disabled: '' }), onchange: (ev) => { if (ev.target.value) saveSetting({ [k]: ev.target.value }); } });
  return [
    h('div', { class: 'set-check time-row' }, ariaL(h('input', { type: 'checkbox', ...(SET.autoSleep ? { checked: '' } : {}), onchange: async (ev) => { await saveSetting({ autoSleep: ev.target.checked }); openSettings(); } }), t('set.autoSleep')),
      h('span', null, t('set.autoSleep')), h('span', null, t('set.autoSleepFrom')), ariaL(timeInp('autoSleepFrom'), t('set.autoSleep') + ' ' + t('set.autoSleepFrom')),
      h('span', null, t('set.timeTo')), ariaL(timeInp('autoSleepTo'), t('set.timeTo'))),
    h('div', { class: 'set-hint flat' }, t('set.autoSleepHint', { v: sleepName(SET.sleepLast || 30) })),
  ];
}
async function dlRulesSection(row, sel) {
  let st = { bytes: 0, pending: 0, block: '' };
  try { st = await api.dl.rules(); } catch { /* not available */ }
  const delVal = !SET.autoDeleteDl ? 'never' : SET.autoDeleteDays ? String(SET.autoDeleteDays) : 'now';
  const timeInp = (k) => h('input', { class: 'inp sm time', type: 'time', value: SET[k] || '', ...(SET.dlTimeOn ? {} : { disabled: '' }), onchange: (ev) => { if (ev.target.value) saveSetting({ [k]: ev.target.value }); } });
  const chk = (k, label, onchange) => h('input', { type: 'checkbox', ...(SET[k] ? { checked: '' } : {}), onchange: onchange || ((ev) => saveSetting({ [k]: ev.target.checked })) });
  return [
    row(t('set.delPlayed'), sel(delVal, [['never', t('set.delNever')], ['now', t('set.delNow')], ...DL_DAYS.map((d) => [String(d), t('set.delDays', { n: d })])],
      (v) => saveSetting(v === 'never' ? { autoDeleteDl: false } : { autoDeleteDl: true, autoDeleteDays: v === 'now' ? 0 : +v }))),
    row(t('set.keepN'), sel(String(SET.dlKeepN || 0), [['0', t('set.keepAll')], ...DL_KEEP.map((n) => [String(n), t('set.keepNewest', { n })])], (v) => saveSetting({ dlKeepN: +v }))),
    row(t('set.maxGB'), sel(String(SET.dlMaxGB || 0), [['0', t('set.noLimit')], ...DL_GB.map((n) => [String(n), n + ' GB'])], (v) => saveSetting({ dlMaxGB: +v }))),
    h('div', { class: 'set-hint' }, t('set.usage', { u: fmtBytes(st.bytes) }) + (st.overLimit ? ' ' + t('set.overLimit') : '') + ' ' + t('set.rulesHint')),
    h('h3', { class: 'set-h' }, t('set.autoDlHead')),
    h('label', { class: 'set-check first' }, chk('dlNoMetered'), t('set.noMetered')),
    h('div', { class: 'set-check time-row' }, ariaL(chk('dlTimeOn', null, async (ev) => { await saveSetting({ dlTimeOn: ev.target.checked }); openSettings(); }), t('set.timeFrom') + ' … ' + t('set.timeTo')),
      h('span', null, t('set.timeFrom')), ariaL(timeInp('dlFrom'), t('set.timeFrom')), h('span', null, t('set.timeTo')), ariaL(timeInp('dlTo'), t('set.timeTo'))),
    h('div', { class: 'set-hint' }, t('set.autoDlHint') + (st.pending ? ' ' + t('set.pending', { n: st.pending }) + (st.block ? ' (' + t('set.why.' + st.block) + ')' : '') : '')),
    // (since 3.5.6, off by default) download the first episodes of 'Up next' ahead, see downloads::queue_prefetch
    h('label', { class: 'set-check' }, chk('qDlOn', null, async (ev) => { await saveSetting({ qDlOn: ev.target.checked }); openSettings(); }), t('set.qDl')),
    SET.qDlOn ? row(t('set.qDlN'), sel(String(SET.qDlN || 3), [1, 2, 3, 5, 10].map((n) => [String(n), String(n)]), (v) => saveSetting({ qDlN: +v }))) : null,
    SET.qDlOn ? h('label', { class: 'set-check' }, chk('qDlWifi'), t('set.qDlWifi')) : null,
    h('div', { class: 'set-hint' }, t('set.qDlHint')),
  ].filter(Boolean);
}
function outputRow(row) {
  const s = h('select', { class: 'sel', onchange: async (ev) => {
    const v = ev.target.value, o = ev.target.selectedOptions[0];
    audioSink = v ? { id: v, label: o.dataset.label || '' } : null;
    try { if (audioSink) localStorage.setItem('audioSink', JSON.stringify(audioSink)); else localStorage.removeItem('audioSink'); } catch {}
    await applySink();
  } });
  const paint = async () => {
    const list = await outputDevices();
    const opts = [h('option', { value: '' }, t('set.outputDefault'))];
    for (const d of list) opts.push(h('option', { value: d.deviceId, 'data-label': d.label }, d.label || t('set.outputUnnamed')));
    if (audioSink && !list.some((d) => d.deviceId === audioSink.id || (d.label && d.label === audioSink.label))) opts.push(h('option', { value: audioSink.id, 'data-label': audioSink.label }, t('set.outputMissing', { l: audioSink.label || '?' })));
    s.replaceChildren(...opts);
    const cur = audioSink ? (list.find((d) => d.deviceId === audioSink.id || (d.label && d.label === audioSink.label)) || {}).deviceId || audioSink.id : '';
    s.value = cur;
  };
  outputPaint = () => { if (s.isConnected) paint(); else outputPaint = null; };
  paint();
  return row(t('set.output'), s);
}
// Updates in the settings (tab 'Other'): automatic check on/off, automatic installation (only where the program can update itself),
// 'Check now' with the result and - for an update - 'Restart and update'
function updateSection() {
  const res = h('div', { class: 'set-desc' });
  const show = (u) => {
    if (!u) { res.replaceChildren(); return; }
    if (u.state === 'new' || u.state === 'downloading' || u.state === 'ready') {
      res.replaceChildren(t(u.state === 'ready' ? 'upd.ready' : 'upd.new', { v: u.version }) + ' ',
        u.install ? h('button', { class: 'link-btn', onclick: installUpdate }, t('upd.restart')) : h('button', { class: 'link-btn', onclick: () => api.openExternal(u.url) }, t('upd.open')));
    } else if (u.state === 'current') res.textContent = t('upd.current', { v: SET.version || '' });
    else res.textContent = t('upd.error', { e: u.error || '?' });
  };
  api.update.state().then(show).catch(() => {});
  return h('div', null,
    h('div', { class: 'set-row' },
      h('label', { class: 'set-check first' }, h('input', { type: 'checkbox', ...(SET.updateCheck !== false ? { checked: '' } : {}), onchange: (ev) => saveSetting({ updateCheck: ev.target.checked }) }), t('upd.check')),
      h('button', { class: 'btn sec sm', onclick: async (ev) => { ev.currentTarget.disabled = true; res.textContent = t('ch.loading'); const u = await api.update.check(); show(u); showUpdate(u); ev.target.disabled = false; } }, t('upd.now'))),
    SET.canUpdate ? h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.updateAuto !== false ? { checked: '' } : {}), onchange: (ev) => saveSetting({ updateAuto: ev.target.checked }) }), t('upd.auto')) : null,
    SET.canUpdate ? h('div', { class: 'set-hint' }, t('upd.autoHint')) : null,
    res);
}
// Tab 'Sync' of the settings. Off: explanation and the folder choices - quick buttons for the sync services found on this computer
// (iCloud Drive, OneDrive, Dropbox, Google Drive, Nextcloud, sciebo, ownCloud; see candidates.rs) and 'Choose another
// folder'. On: the folder (change / switch off), the state of the last synchronisation and the other devices, 'Synchronise now'.
// Always: the option to synchronise the settings too. The state is updated while the window is open (event 'sync:status').
let syncStatus = { on: false }, syncPaint = null;
// Readable name of the sync folder: the found sync service it lies in and the folders below it ('iCloud Drive › Mediaverse Podcasts Sync'),
// otherwise the full path
function syncDirName(p, cands) {
  const norm = (x) => x.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
  const c = cands.filter((x) => norm(p) === norm(x.path) || norm(p).startsWith(norm(x.path) + '/')).sort((x, y) => y.path.length - x.path.length)[0];
  if (!c) return p;
  return c.label + p.slice(c.path.length).split(/[\\/]/).filter(Boolean).map((x) => ' › ' + x).join('');
}
// '5 minutes ago' in the UI language
function relTime(ms) {
  const d = (ms - Date.now()) / 1000, rtf = new Intl.RelativeTimeFormat(LOC, { numeric: 'auto' });
  for (const [u, n] of [['day', 86400], ['hour', 3600], ['minute', 60]]) if (Math.abs(d) >= n) return rtf.format(Math.round(d / n), u);
  return rtf.format(0, 'minute');
}
async function syncSection() {
  const [cands, st] = await Promise.all([api.sync.candidates(), api.sync.status()]);
  syncStatus = st || syncStatus;
  const box = h('div');
  const choose = async (p) => {
    const r = await api.sync.choose(p || null, t('set.syncChooseTitle'));
    if (r && r.error) toast(t(/EPERM|EACCES/.test(r.error) ? 'set.syncErrPerm' : 'set.syncErr', { e: r.error }));
    else if (r && r.settings) { SET = { ...SET, ...r.settings }; syncStatus = { on: true, at: 0, devices: [] }; paint(); }
  };
  const paint = () => {
    const S = syncStatus || {};
    if (!SET.syncDir) {
      box.replaceChildren(h('div', { class: 'set-desc' }, t('set.syncIntro')),
        h('div', { class: 'btns sync-btns' }, cands.map((c) => h('button', { class: 'btn sec sm', title: c.path, onclick: () => choose(c.path) }, c.label)),
          h('button', { class: 'btn sec sm', onclick: () => choose(null) }, t('set.syncOther'))));
      return;
    }
    const err = S.error ? t(/EPERM|EACCES/.test(S.error) ? 'set.syncErrPerm' : 'set.syncErr', { e: S.error }) : null;
    const others = (S.devices || []).map((d) => `${d.name} (${relTime(d.written)})`);
    box.replaceChildren(
      h('div', { class: 'set-row' }, h('label', { class: 'set-l' }, t('set.syncFolder')), h('div', { class: 'dirctl' },
        h('span', { class: 'dirp', title: SET.syncDir }, syncDirName(SET.syncDir, cands)),
        h('button', { class: 'btn sec sm', onclick: () => choose(null) }, t('set.syncChange')),
        h('button', { class: 'btn sec sm', onclick: async () => { SET = { ...SET, ...(await api.sync.off()) }; syncStatus = { on: false }; paint(); } }, t('set.syncOff')))),
      h('div', { class: 'sync-state' + (err ? ' err' : '') }, err || (S.at ? t('set.syncLast', { t: relTime(S.at) }) : t('set.syncNever'))),
      h('div', { class: 'set-desc' }, others.length ? t('set.syncDevices', { d: others.join(', ') }) : t('set.syncNoDevices')),
      h('div', { class: 'btns' }, h('button', { class: 'btn sec sm', onclick: async (ev) => {
        ev.currentTarget.disabled = true;
        syncStatus = (await api.sync.now()) || syncStatus; paint();
        if (!syncStatus.error) toast(t('set.syncDone'));
      } }, t('set.syncNow'))));
  };
  // Option 'Synchronise settings' (stays outside the repainted part)
  const setOpt = h('div', null,
    h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET.syncSettings ? { checked: '' } : {}), onchange: async (ev) => { SET = { ...SET, ...(await api.sync.settings(ev.target.checked)) }; } }), t('set.syncSettings')),
    h('div', { class: 'set-desc' }, t('set.syncSettingsHint')));
  syncPaint = () => { if (box.isConnected) paint(); else syncPaint = null; };
  paint();
  return h('div', null, box, setOpt);
}
api.on('sync:status', (st) => { syncStatus = st; if (syncPaint) syncPaint(); });
// Section 'Podcast apps (gpodder)' of the tab 'Sync': service (off / Nextcloud with 'GPodder Sync' / gpodder.net or a compatible server),
// server address (gpodder.net is the default of its kind), user name and password (a stored password is not shown; an empty field keeps
// it), 'Save and synchronise', the state of the last round and 'Synchronise now'. Errors: wrong login, server/app not found, others.
let gpStatus = { on: false }, gpPaint = null;
async function gpodderSection() {
  const [st, cur] = await Promise.all([api.gpodder.status(), api.settings.get()]);
  gpStatus = st || gpStatus; SET = { ...SET, ...cur };
  const svc = h('select', { class: 'sel' }, [['', t('gp.off')], ['nextcloud', t('gp.nextcloud')], ['gpodder', t('gp.gpodder')]].map(([v, l]) => h('option', { value: v, ...(v === (SET.gpService || '') ? { selected: '' } : {}) }, l)));
  const server = h('input', { class: 'inp', type: 'url', spellcheck: 'false', value: SET.gpServer || '' });
  const user = h('input', { class: 'inp', type: 'text', spellcheck: 'false', autocomplete: 'off', value: SET.gpUser || '' });
  const pass = h('input', { class: 'inp', type: 'password', autocomplete: 'new-password', placeholder: SET.gpHasPass ? t('gp.passKept') : '' });
  const state = h('div', { class: 'sync-state' });
  const fields = h('div', { class: 'gp-fields' });
  const paintFields = () => {
    const v = svc.value;
    server.placeholder = v === 'nextcloud' ? 'https://cloud.example.org' : 'https://gpodder.net';
    fields.classList.toggle('hidden', !v);
  };
  const paint = () => {
    const S = gpStatus || {};
    const err = S.error ? t(S.error === 'AUTH' ? 'gp.errAuth' : S.error === 'NOTFOUND' ? (SET.gpService === 'nextcloud' ? 'gp.errApp' : 'gp.errServer') : 'gp.err', { e: S.error }) : null;
    state.classList.toggle('err', !!err);
    state.textContent = !SET.gpService ? '' : S.busy ? t('ch.loading') : err || (S.at ? t('set.syncLast', { t: relTime(S.at) }) : t('set.syncNever'));
  };
  gpPaint = () => { if (state.isConnected) paint(); else gpPaint = null; };
  svc.onchange = paintFields;
  const save = h('button', { class: 'btn sm', onclick: async (ev) => {
    const b = ev.currentTarget; b.disabled = true; state.classList.remove('err'); state.textContent = t('ch.loading');
    const r = await api.gpodder.set({ service: svc.value, server: server.value, user: user.value, pass: pass.value || undefined });
    SET = { ...SET, ...r.settings }; gpStatus = r.status || gpStatus; pass.value = ''; pass.placeholder = SET.gpHasPass ? t('gp.passKept') : '';
    b.disabled = false; paint();
    if (SET.gpService && !gpStatus.error) toast(t('set.syncDone'));
  } }, t('gp.save'));
  const now = h('button', { class: 'btn sec sm', onclick: async (ev) => { ev.currentTarget.disabled = true; gpStatus = (await api.gpodder.now()) || gpStatus; ev.target.disabled = false; paint(); } }, t('set.syncNow'));
  fields.append(
    h('div', { class: 'set-row' }, h('label', { class: 'set-l' }, t('gp.server')), server),
    h('div', { class: 'set-row' }, h('label', { class: 'set-l' }, t('gp.user')), user),
    h('div', { class: 'set-row' }, h('label', { class: 'set-l' }, t('gp.pass')), pass));
  paintFields(); paint();
  return h('div', null,
    h('div', { class: 'set-h' }, t('gp.title')),
    h('div', { class: 'set-desc' }, t('gp.intro')),
    h('div', { class: 'set-row' }, h('label', { class: 'set-l' }, t('gp.service')), svc),
    fields,
    h('div', { class: 'btns' }, save, SET.gpService ? now : null),
    state);
}
api.on('gp:status', (st) => { gpStatus = st; if (gpPaint) gpPaint(); });
// Section 'WordPress' of the tab 'Sync' (plugin 'AUTEVICO Mediaverse Podcasts Sync' for WordPress, see wpsync.rs and syncctl.rs). Off: address, user name,
// password, 'Register device'. Then by state: 'pending' - the registration code to enter in WordPress (or, if it is no longer known or
// expired, 'Register again'); 'active' - user, last round, other devices, interval set in WordPress, 'Synchronise now'; 'password' - the
// password was changed in WordPress: field for the new one; 'removed' / 'forbidden' - explanation and 'Register again'. Always 'Disconnect'.
const WP_ERRORS = ['bad_url', 'https', 'not_found', 'network', 'invalid_login', 'forbidden', 'no_password', 'blocked', 'version', 'bad_signature', 'too_large'];
const wpErr = (e) => (WP_ERRORS.includes(e) ? t('wp.e.' + e) : t('wp.err', { e }));
let wpStatus = { on: false }, wpPaint = null;
async function wordpressSection() {
  const [st, cur] = await Promise.all([api.wordpress.status(), api.settings.get()]);
  wpStatus = st || wpStatus; SET = { ...SET, ...cur };
  let form = false; // (registration form shown again: 'Register again')
  const box = h('div');
  const field = (label, el) => h('div', { class: 'set-row' }, h('label', { class: 'set-l' }, t(label)), el);
  const msg = (text, err) => h('div', { class: 'sync-state' + (err ? ' err' : '') }, text);
  function registerForm() {
    const url = h('input', { class: 'inp', type: 'url', spellcheck: 'false', placeholder: 'https://example.org', value: SET.wpUrl || '' });
    const user = h('input', { class: 'inp', type: 'text', spellcheck: 'false', autocomplete: 'off', value: SET.wpUser || '' });
    const pass = h('input', { class: 'inp', type: 'password', autocomplete: 'new-password' });
    const state = msg('');
    const go = h('button', { class: 'btn sm', onclick: async (ev) => {
      if (!url.value.trim() || !user.value.trim() || !pass.value) { state.classList.add('err'); state.textContent = t('wp.empty'); return; }
      const b = ev.currentTarget; b.disabled = true; state.classList.remove('err'); state.textContent = t('wp.working');
      const r = await api.wordpress.connect({ url: url.value, user: user.value, password: pass.value });
      b.disabled = false;
      if (r.error) { state.classList.add('err'); state.textContent = wpErr(r.error); return; }
      pass.value = ''; SET = { ...SET, ...r.settings }; wpStatus = r.status; form = false; paint();
    } }, t('wp.connect'));
    pass.onkeydown = (ev) => { if (ev.key === 'Enter') go.click(); };
    return [field('wp.url', url), field('wp.user', user), field('wp.pass', pass), h('div', { class: 'btns' }, go,
      form ? h('button', { class: 'btn sec sm', onclick: () => { form = false; paint(); } }, t('info.cancel')) : null), state];
  }
  function paint() {
    const S = wpStatus || {};
    const again = h('button', { class: 'btn sm', onclick: () => { form = true; paint(); } }, t('wp.reregister'));
    const off = h('button', { class: 'btn sec sm', onclick: async () => { const r = await api.wordpress.off(); SET = { ...SET, ...r.settings }; wpStatus = r.status; form = false; paint(); } }, t('wp.off'));
    let body;
    if (!SET.wpOn || form) body = registerForm();
    else if (S.state === 'pending' || S.state === 'unknown' || !S.state) {
      body = S.code
        ? [h('div', { class: 'wp-code-l' }, t('wp.codeH')), h('div', { class: 'wp-code', 'aria-live': 'polite' }, S.code.code),
          h('div', { class: 'set-desc' }, t('wp.codeHint', { t: new Date(S.code.expires).toLocaleTimeString(LOC, { hour: '2-digit', minute: '2-digit' }) })),
          msg(S.error && S.state !== 'pending' ? wpErr(S.error) : t('wp.waiting'), S.error && S.state !== 'pending'), h('div', { class: 'btns' }, off)]
        : [msg(S.state === 'pending' ? t('wp.noCode') : t('wp.waiting')), h('div', { class: 'btns' }, again, off)];
    } else if (S.state === 'password') {
      const pass = h('input', { class: 'inp', type: 'password', autocomplete: 'new-password' });
      const state = msg(t('wp.password'), true);
      const ok = h('button', { class: 'btn sm', onclick: async (ev) => {
        if (!pass.value) return;
        const b = ev.currentTarget; b.disabled = true; state.classList.remove('err'); state.textContent = t('wp.working');
        const r = await api.wordpress.repass(pass.value);
        b.disabled = false;
        if (r.error) { state.classList.add('err'); state.textContent = wpErr(r.error); return; }
        wpStatus = r.status; paint(); toast(t('set.syncDone'));
      } }, t('wp.confirm'));
      pass.onkeydown = (ev) => { if (ev.key === 'Enter') ok.click(); };
      body = [state, field('wp.pass', pass), h('div', { class: 'btns' }, ok, off)];
    } else if (S.state === 'removed' || S.state === 'forbidden') {
      body = [msg(t(S.state === 'removed' ? 'wp.removed' : 'wp.forbidden'), true), h('div', { class: 'btns' }, again, off)];
    } else {
      const others = (S.devices || []).map((d) => `${d.name} (${relTime(d.written)})`);
      const err = S.error ? wpErr(S.error) : null;
      body = [h('div', { class: 'set-desc' }, t('wp.active', { u: S.user || SET.wpUser, a: (S.base || SET.wpUrl || '').replace(/^https?:\/\//, '').replace(/\/(wp-json\/.*|\?rest_route=.*)$/, '') })),
        msg(err || (S.at ? t('set.syncLast', { t: relTime(S.at) }) : t('set.syncNever')), !!err),
        h('div', { class: 'set-desc' }, others.length ? t('set.syncDevices', { d: others.join(', ') }) : t('set.syncNoDevices')),
        S.interval ? h('div', { class: 'set-desc' }, (S.interval === 1 ? t('wp.interval1') : t('wp.interval', { n: S.interval }))) : null,
        h('div', { class: 'btns' }, h('button', { class: 'btn sm', onclick: async (ev) => {
          ev.currentTarget.disabled = true; wpStatus = (await api.wordpress.now()) || wpStatus; paint();
          if (!wpStatus.error) toast(t('set.syncDone'));
        } }, t('set.syncNow')), off)];
    }
    box.replaceChildren(...body.flat().filter(Boolean));
  }
  wpPaint = () => { if (box.isConnected) paint(); else wpPaint = null; };
  paint();
  return h('div', { class: 'wp-sec' }, h('div', { class: 'set-h' }, t('wp.title')), h('div', { class: 'set-desc' }, t('wp.intro')), box);
}
api.on('wp:status', (st) => { wpStatus = st; if (wpPaint) wpPaint(); });
// Settings of another device were taken over (synchronisation of settings): apply them like a change made here
api.on('settings:changed', (s) => {
  const langBefore = SET.lang;
  SET = { ...SET, ...s };
  applyAccent(); applyDiscoverUI(); applyStatsUI(); updateSkipUI(); soundApply(); shakeWatch(); applyA11y();
  if (SET.lang !== langBefore) { applyLang(); rerender(); }
  else if (state.route && state.route.name === 'latest') rerender(); // (the period of 'Latest episodes' may have changed)
  if (state.route && !viewOn(state.route.name)) go({ name: startView() }, { replace: true });
  else if (state.route && state.route.name === 'home') rerender(); // (recommendations from outside the subscriptions on/off)
  if (document.querySelector('.sheet.set')) openSettings();
});
// Values of another device were taken over: the loaded, paused episode jumps to the new position (the lists are reloaded by 'data:changed')
api.on('sync:applied', async ({ eps }) => {
  const e = state.ep;
  if (!e || e.live || !eps.includes(e.id) || !media.paused) return;
  const n = await api.eps.get(e.id); if (!n) return;
  e.position = n.position; e.played = n.played;
  if (Number.isFinite(media.duration)) media.currentTime = n.played ? 0 : Math.min(n.position, media.duration);
});
// Top bar of the main area (see #topbar in styles.css): placed exactly over the main area without its scroll bar (on every size change);
// on scrolling it gets its background (.scrolled) and shows the title of the view (the first h1 of the page) once that heading has
// scrolled below it (.titled)
const topbar = $('#topbar'), topbarTitle = $('#topbar-title');
function placeTopbar() {
  const r = main.getBoundingClientRect();
  topbar.style.left = r.left + 'px'; topbar.style.width = main.clientWidth + 'px';
}
function paintTopbar() {
  topbar.classList.toggle('scrolled', main.scrollTop > 2);
  const h1 = main.querySelector('h1');
  const hidden = !!h1 && h1.getBoundingClientRect().bottom < topbar.getBoundingClientRect().bottom;
  if (h1) topbarTitle.textContent = h1.textContent;
  topbar.classList.toggle('titled', hidden);
}
new ResizeObserver(placeTopbar).observe(main);
window.addEventListener('resize', placeTopbar);
main.addEventListener('scroll', paintTopbar, { passive: true });
placeTopbar();
// The gear at the top right opens the settings, the question mark next to it the help
$('#btn-settings').onclick = openSettings;

/* ================= Phones (Android, iOS) ================= */
// The sidebar is a drawer there: the button at the top left opens it; choosing a view or a function in it, or a tap beside it, closes it
// again. The system back button first closes an open menu or window (and the drawer), otherwise it returns to the previous view.
if (MOBILE) {
  const root = document.documentElement;
  setIcon('#btn-menu', 'menu', 22);
  $('#btn-menu').onclick = (e) => { e.stopPropagation(); root.classList.toggle('nav-open'); };
  document.addEventListener('click', (e) => {
    if (root.classList.contains('nav-open') && (!e.target.closest('#sidebar') || e.target.closest('.nav-i, .link'))) root.classList.remove('nav-open');
  }, true);
  window.addEventListener('popstate', () => {
    if (overlay.childElementCount || root.classList.contains('nav-open')) {
      // Only something on top was closed: the view stays, so its history entry is put back
      closeOverlay();
      root.classList.remove('nav-open');
      history.pushState({ v: state.history.length }, '');
    } else back();
  });
}
setIcon('#btn-help', 'help', 20);
$('#btn-help').onclick = () => openHelp();
// Help window: the topics of window.HELP (help.js) in the UI language (otherwise English) - a list of topics on the left, the text on the
// right. Opened by the question mark, the menu 'Help' (macOS) and F1.
function openHelp(topic = 0) {
  closeOverlay();
  const lang = window.HELP && window.HELP[LANG] ? LANG : 'en';
  const topics = (window.HELP && window.HELP[lang]) || [];
  const body = h('div', { class: 'help-body' });
  const nav = h('div', { class: 'help-nav' });
  const show = (i) => {
    nav.querySelectorAll('button').forEach((b, k) => b.classList.toggle('on', k === i));
    const [title, ...paras] = topics[i];
    body.replaceChildren(h('h3', null, title), ...paras.map((p) => (Array.isArray(p) ? h('ul', null, p.map((li) => h('li', null, li))) : h('p', null, p))));
    body.scrollTop = 0;
  };
  topics.forEach(([title], i) => nav.append(h('button', { onclick: () => show(i) }, title)));
  const back = h('div', { class: 'sheet-back', onmousedown: (ev) => { if (ev.target === back) closeOverlay(); } },
    h('div', { class: 'sheet help', role: 'dialog' },
      h('button', { class: 'icon-btn x', title: t('set.close'), onclick: closeOverlay, html: icon('close', 18) }),
      h('h2', null, t('help.title')), h('div', { class: 'help-cols' }, nav, body)));
  overlay.append(back);
  if (topics.length) show(Math.min(topic, topics.length - 1));
}
setIcon('#btn-settings', 'gear', 20);

// Program start: load settings, apply language/color, load data, open the start view (start page, or 'Discover' without subscriptions)
// and restore the last played episode in a paused state
(async function init() {
  try { SET = { ...SET, ...(await api.settings.get()) }; } catch {}
  applyAccent(); applyLang(); if (typeof applyA11y === 'function') applyA11y();
  subsStyle();
  UI_MARKS.push(['ui settings', Date.now()]);
  await Promise.all([loadShows(), queueRefresh(), loadPrivateShows(), loadReminders()]);
  soundApply(); // (before the last episode is restored: its source depends on it)
  (await api.dl.active()).forEach((d) => state.dl.set(d.id, d));
  updateBadges();
  UI_MARKS.push(['ui library', Date.now()]);
  await go({ name: firstView() }, { replace: true });
  UI_MARKS.push(['ui first view', Date.now()]);
  // (after the first view: the review of the year is computed from the statistics and only adds an entry to the sidebar)
  setTimeout(() => { loadReview(); setInterval(loadReview, 3600e3); }, 4000);
  // restore the last played episode (paused)
  try { const last = Number(localStorage.getItem('lastEp')); if (last) playEpisode(last, { autostart: false }); } catch {}
  // (a quick action of the app icon that started the program, see shortcuts.rs)
  if (MOBILE) api.shortcutTake().then((k) => { if (k) setTimeout(() => runShortcut(k), 300); }).catch(() => {});
  // (after restoring a backup the UI was loaded anew: confirm it)
  try { if (sessionStorage.getItem('bkRestored')) { sessionStorage.removeItem('bkRestored'); toast(t('bk.restored'), 4000); } } catch {}
  api.startupTimes(UI_MARKS).catch(() => {});
})();
