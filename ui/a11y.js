'use strict';
/* AUTEVICO Mediaverse Podcasts - accessibility (since 3.3.0). Loaded after app.js and uses its helpers ($, h, t, SET, api, overlay,
   closeOverlay, main, el, media, state). Everything here works for the whole UI at once, so that the views do not each need their own code:

   1. Keyboard: every clickable element can be reached with Tab (h() in app.js gives clickable non-buttons role=button and tabindex=0);
      Enter/Space activate it. In lists and grids (episode rows, tiles, cards, bookmarks, search results, the sidebar) the arrow keys move
      to the neighbouring entry, Home/End to the first/last. The context menu key or Shift+F10 opens the menu that a right click opens.
      Menus: arrow keys, Home/End, first letter, Esc. Windows: Tab stays inside, the first field gets the focus, Esc closes, and afterwards
      the focus returns to where it was. A 'Skip to content' link and F6 (next area: sidebar, content, player) jump between the areas.
   2. Screen readers: two invisible live regions announce messages (politely, errors at once), the name of a new view and the chapter
      changes; the areas of the window have names (index.html: data-aria), the sliders say their value as text.
   3./4. Seeing and motion (settings, tab 'Accessibility'; all OFF by default, the system settings are deliberately not taken over):
      font size (zoom of the window, see platform::apply_theme), a clear focus ring, higher contrast, states also as symbols/text, reduced
      motion, longer messages. applyA11y() sets the matching classes on <html> (a11y-focus, a11y-contrast, a11y-icons, a11y-motion);
      styles.css does the rest. */

/* ---------------- Announcements for screen readers ---------------- */
// Two visually hidden live regions: 'status' (polite: read when the reader is idle) and 'alert' (urgent: interrupts). The text is cleared
// first and set a moment later, so that the same message twice in a row is read again.
const srPolite = h('div', { class: 'sr-only', role: 'status', 'aria-live': 'polite' });
const srAlert = h('div', { class: 'sr-only', role: 'alert', 'aria-live': 'assertive' });
document.body.append(srPolite, srAlert);
function announce(msg, urgent) {
  const box = urgent ? srAlert : srPolite;
  box.textContent = '';
  setTimeout(() => { box.textContent = msg; }, 60);
}

/* ---------------- Settings ---------------- */
// Applies the settings of the tab 'Accessibility' (at the start and after every change). The texts that the state symbols show
// (a11y-icons, see styles.css) are passed as CSS variables, so that they follow the language.
function applyA11y() {
  const r = document.documentElement;
  r.classList.toggle('a11y-focus', !!SET.a11yFocus);
  r.classList.toggle('a11y-contrast', !!SET.a11yContrast);
  r.classList.toggle('a11y-icons', !!SET.a11yIcons);
  r.classList.toggle('a11y-motion', !!SET.a11yMotion);
  const q = (s) => JSON.stringify(s);
  r.style.setProperty('--st-played', q('✓ ' + t('ep.played') + ' · '));
  r.style.setProperty('--st-now', q('▶ ' + t('a11y.nowPlaying') + ' · '));
  // Android cannot zoom the WebView from the core (set_zoom): the page scales itself there; elsewhere the core zooms the window
  const z = Math.min(200, Math.max(80, Number(SET.fontScale) || 100));
  r.style.zoom = api.platform === 'android' && z !== 100 ? String(z / 100) : '';
}
// Scrolling with animation only without 'Reduce motion' (for scrollBy/scrollTo/scrollIntoView)
const scrollMode = () => (SET.a11yMotion ? 'auto' : 'smooth');

// Tab 'Accessibility' of the settings
function a11ySection() {
  const check = (key, label, hint) => h('div', null,
    h('label', { class: 'set-check' }, h('input', { type: 'checkbox', ...(SET[key] ? { checked: '' } : {}), onchange: async (ev) => { await saveSetting({ [key]: ev.target.checked }); applyA11y(); } }), t(label)),
    hint ? h('div', { class: 'set-desc a11y-hint' }, t(hint)) : null);
  const scale = h('select', { class: 'sel', id: 'set-fontscale', onchange: async (ev) => { await saveSetting({ fontScale: Number(ev.target.value) }); applyA11y(); } },
    [90, 100, 110, 125, 150, 175].map((v) => h('option', { value: v, ...(v === (Number(SET.fontScale) || 100) ? { selected: '' } : {}) }, v + ' %' + (v === 100 ? ' – ' + t('a11y.default') : ''))));
  return h('div', null,
    h('div', { class: 'set-desc' }, t('a11y.intro')),
    h('div', { class: 'set-row' }, h('label', { class: 'set-l', for: 'set-fontscale' }, t('a11y.fontScale')), scale),
    check('a11yFocus', 'a11y.focus', 'a11y.focusHint'),
    check('a11yContrast', 'a11y.contrast', 'a11y.contrastHint'),
    check('a11yIcons', 'a11y.icons', 'a11y.iconsHint'),
    check('a11yMotion', 'a11y.motion', 'a11y.motionHint'),
    check('toastLong', 'a11y.toastLong', null));
}

/* ---------------- Skip link and areas ---------------- */
// 'Skip to content': the first stop of the Tab key (visible only when focused); data-t is translated with the other static texts
const skip = h('a', { class: 'skip', href: '#main', 'data-t': 'a11y.skip', onclick: (ev) => { ev.preventDefault(); focusArea('main'); } }, t('a11y.skip'));
document.body.prepend(skip);
main.tabIndex = -1;
// Focuses an area: 'nav' (current entry of the sidebar), 'main' (first entry of the view, else the area itself), 'player' (play button)
function focusArea(name) {
  if (name === 'nav') {
    if (MOBILE) document.documentElement.classList.add('nav-open');
    ($('.nav-i.on') || $('.nav-i') || $('#search')).focus();
  } else if (name === 'player') el.play.focus();
  else (main.querySelector(FOCUSABLE) || main).focus({ preventScroll: false });
}
// F6 (key action 'region'): sidebar -> content -> player -> sidebar ...
function nextArea() {
  const a = document.activeElement;
  const cur = a && a.closest('#sidebar') ? 'nav' : a && a.closest('#main, #panel, #topbar') ? 'main' : a && a.closest('#player, #stage') ? 'player' : null;
  focusArea(cur === 'nav' ? 'main' : cur === 'main' ? 'player' : 'nav');
}

/* ---------------- Keyboard: buttons, context menus, lists ---------------- */
const FOCUSABLE = 'button:not([disabled]), a[href], input:not([disabled]):not([type=hidden]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
// Entries of lists and grids between which the arrow keys move
const ITEM_SEL = '.ep[data-ep], .tile, .card, .bm-i, .res, .nav-i, .tr-row, .ch-row, .pl-row';
const isNative = (x) => /^(BUTTON|A|INPUT|SELECT|TEXTAREA|SUMMARY|OPTION|LABEL)$/.test(x.tagName);
const visible = (x) => x.offsetParent !== null || getComputedStyle(x).position === 'fixed';
const focusables = (root) => [...root.querySelectorAll(FOCUSABLE)].filter(visible);

// The area in which arrow keys look for neighbours (a list does not jump into the sidebar or a window)
const areaOf = (x) => x.closest('.sheet, .menu, #nav, #panel, #main') || document.body;
// Neighbour of an entry in a direction: the nearest entry whose centre lies in that direction (works for lists, grids and rows of cards)
function neighbour(item, dir) {
  const r0 = item.getBoundingClientRect(), x0 = r0.left + r0.width / 2, y0 = r0.top + r0.height / 2;
  let best = null, bestD = Infinity;
  for (const c of areaOf(item).querySelectorAll(ITEM_SEL)) {
    if (c === item || !visible(c)) continue;
    const r = c.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
    const dx = x - x0, dy = y - y0;
    const main = dir === 'down' ? dy : dir === 'up' ? -dy : dir === 'right' ? dx : -dx;
    const side = dir === 'down' || dir === 'up' ? Math.abs(dx) : Math.abs(dy);
    if (main < 4) continue;
    // (a row below that is far to the side counts less than one straight below)
    const d = main + side * 2;
    if (d < bestD) { bestD = d; best = c; }
  }
  return best;
}
// Moves the focus to an entry: the same kind of control as before (e.g. the download button of the next row), else its first one
function focusItem(item, fromItem, from) {
  let target = item.matches(FOCUSABLE) ? item : null;
  if (!target) {
    const list = focusables(item);
    const idx = fromItem && from ? focusables(fromItem).indexOf(from) : -1;
    target = list[idx] || list[0];
  }
  if (target) { target.focus({ preventScroll: true }); target.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: scrollMode() }); }
}

// Menus (role=menu, made by popup() in app.js): arrow keys, Home/End, first letter; Tab closes the menu
function menuKey(e, menu) {
  const items = [...menu.querySelectorAll('[role=menuitem]')].filter(visible);
  const i = items.indexOf(document.activeElement);
  let n = null;
  if (e.key === 'ArrowDown') n = items[(i + 1) % items.length];
  else if (e.key === 'ArrowUp') n = items[(i - 1 + items.length) % items.length];
  else if (e.key === 'Home') n = items[0];
  else if (e.key === 'End') n = items[items.length - 1];
  else if (e.key === 'Tab') { e.preventDefault(); closeOverlay(); return true; }
  else if (e.key.length === 1 && /\S/.test(e.key) && !e.ctrlKey && !e.metaKey && !e.altKey) {
    const k = e.key.toLocaleLowerCase();
    n = [...items.slice(i + 1), ...items.slice(0, i + 1)].find((x) => x.textContent.trim().toLocaleLowerCase().startsWith(k));
  }
  if (!n) return false;
  e.preventDefault(); n.focus();
  return true;
}
// Tabs (role=tablist, e.g. the settings): left/right/Home/End choose the neighbouring tab right away
function tabKey(e, tab) {
  const tabs = [...tab.closest('[role=tablist]').querySelectorAll('[role=tab]')].filter(visible);
  const i = tabs.indexOf(tab);
  const n = e.key === 'ArrowRight' ? tabs[(i + 1) % tabs.length] : e.key === 'ArrowLeft' ? tabs[(i - 1 + tabs.length) % tabs.length] : e.key === 'Home' ? tabs[0] : e.key === 'End' ? tabs[tabs.length - 1] : null;
  if (!n) return false;
  e.preventDefault(); n.focus(); n.click();
  return true;
}

// One handler in the capture phase, so that it comes before the shortcuts of the player (Space, arrow keys - see app.js)
document.addEventListener('keydown', (e) => {
  const a = document.activeElement;
  if (!a || keyRecording) return;
  const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(a.tagName) && !/^(checkbox|radio|button|range)$/.test(a.type) || a.isContentEditable;
  const stop = () => { e.preventDefault(); e.stopImmediatePropagation(); };
  // Tab stays inside an open window or menu
  if (e.key === 'Tab' && overlay.childElementCount) {
    const top = overlay.lastElementChild;
    if (top.matches('.menu[role=menu]')) { stop(); closeOverlay(); return; }
    const list = focusables(top);
    if (!list.length) { stop(); return; }
    const i = list.indexOf(a);
    if (e.shiftKey && i <= 0) { stop(); list[list.length - 1].focus(); }
    else if (!e.shiftKey && (i < 0 || i === list.length - 1)) { stop(); list[0].focus(); }
    return;
  }
  const menu = a.closest('[role=menu]');
  if (menu) { if (menuKey(e, menu)) e.stopImmediatePropagation(); return; }
  if (a.getAttribute('role') === 'tab' && tabKey(e, a)) { e.stopImmediatePropagation(); return; }
  if (typing || e.ctrlKey || e.metaKey || e.altKey) return;
  // Enter/Space on an element that acts as a button (role=button, not a real button)
  if ((e.key === 'Enter' || e.key === ' ') && (a.getAttribute('role') === 'button' || a.dataset.act !== undefined) && !isNative(a)) { stop(); a.click(); return; }
  // Context menu key or Shift+F10: the menu of the element (as a right click at its lower left corner)
  if (e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10')) {
    if (a === document.body) return;
    stop();
    const r = a.getBoundingClientRect();
    a.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: r.left + Math.min(24, r.width / 2), clientY: r.bottom }));
    return;
  }
  // Arrow keys and Home/End between the entries of a list or grid (not on sliders: they keep their arrow keys)
  if (a.type === 'range') return;
  const item = a.closest(ITEM_SEL);
  if (!item) return;
  const dir = { ArrowDown: 'down', ArrowUp: 'up', ArrowRight: 'right', ArrowLeft: 'left' }[e.key];
  if (dir) {
    const n = neighbour(item, dir);
    // (left/right in a list with one column: no neighbour - the keys stay with the player, skip back/forward)
    if (!n && (dir === 'left' || dir === 'right')) return;
    stop();
    if (n) focusItem(n, item, a);
    return;
  }
  if (e.key === 'Home' || e.key === 'End') {
    const all = [...areaOf(item).querySelectorAll(ITEM_SEL)].filter(visible);
    const n = e.key === 'Home' ? all[0] : all[all.length - 1];
    if (n) { stop(); focusItem(n, item, a); }
  }
}, true);

/* ---------------- Windows and menus in the overlay ---------------- */
// The last focused element outside the overlay: the focus returns there when the overlay is closed (if nothing else took it).
// Inside the overlay the 'path' of the focused element is remembered, so that a window that is rebuilt after a change (e.g. the
// settings) gets the focus back on the same control.
let returnTo = null, overlayPath = null;
const pathOf = (x, root) => { const p = []; while (x && x !== root) { p.unshift([...x.parentNode.children].indexOf(x)); x = x.parentNode; } return x === root ? p : null; };
const byPath = (root, p) => p.reduce((x, i) => (x && x.children[i]) || null, root);
document.addEventListener('focusin', (e) => {
  if (!overlay.contains(e.target)) { returnTo = e.target; overlayPath = null; return; }
  const top = e.target.closest('#overlay > *');
  overlayPath = top ? { cls: top.className, path: pathOf(e.target, top) } : null;
});
// Prepares a window: role, modal, name from its heading; focus on the first field (or the window itself, so that its name is read)
let dlgN = 0;
function prepDialog(back) {
  const sheet = back.matches('.sheet') ? back : back.querySelector('.sheet');
  if (!sheet || sheet.dataset.a11y) return;
  sheet.dataset.a11y = '1';
  if (!sheet.getAttribute('role')) sheet.setAttribute('role', 'dialog');
  sheet.setAttribute('aria-modal', 'true');
  const h2 = sheet.querySelector('h1, h2');
  if (h2) { if (!h2.id) h2.id = 'dlg-h-' + ++dlgN; sheet.setAttribute('aria-labelledby', h2.id); }
  sheet.tabIndex = -1;
}
function focusInto(top) {
  if (top.contains(document.activeElement)) return;
  // the same control as before a rebuild of the same window
  if (overlayPath && overlayPath.cls === top.className && overlayPath.path) {
    const x = byPath(top, overlayPath.path);
    if (x && x.matches(FOCUSABLE) && visible(x)) { x.focus({ preventScroll: true }); return; }
  }
  if (top.matches('.menu')) { const f = focusables(top)[0]; if (f) f.focus(); return; }
  const field = top.querySelector('input:not([type=hidden]):not([type=checkbox]):not([disabled]), select, textarea');
  const sheet = top.matches('.sheet') ? top : top.querySelector('.sheet') || top;
  (field && visible(field) ? field : sheet).focus({ preventScroll: true });
}
// Rows of the settings ('label  control'): the label names its field (also in parts that are drawn again later, e.g. the sync settings)
let fieldN = 0;
function labelRows(root) {
  root.querySelectorAll('.set-row').forEach((r) => {
    const l = r.querySelector(':scope > label.set-l:not([for])');
    const c = l && r.querySelector('select, input:not([type=checkbox]):not([type=radio]):not([type=hidden]), textarea');
    if (!c || c.getAttribute('aria-label')) return;
    if (!c.id) c.id = 'fld-' + ++fieldN;
    l.htmlFor = c.id;
  });
}
new MutationObserver((recs) => { for (const r of recs) for (const n of r.addedNodes) if (n.nodeType === 1) labelRows(n); }).observe(overlay, { childList: true, subtree: true });
new MutationObserver(() => {
  const top = overlay.lastElementChild;
  // the rest of the window cannot be reached while a window or menu is open (screen readers then stay inside it as well)
  $('#app').inert = !!top;
  if (top) {
    prepDialog(top);
    // (after the window has its content: the field to focus may be added in the same turn)
    requestAnimationFrame(() => { if (top.isConnected) focusInto(top); });
  } else {
    const a = document.activeElement;
    if ((!a || a === document.body) && returnTo && returnTo.isConnected && visible(returnTo)) returnTo.focus({ preventScroll: true });
  }
}).observe(overlay, { childList: true });

/* ---------------- Player: sliders and chapters ---------------- */
// The sliders say their value as text ('12:30 of 45:10', '80 %'); updated at most twice a second during playback
let valT = 0;
function paintSliderText() {
  const d = media.duration, c = media.currentTime;
  el.scrub.setAttribute('aria-valuetext', Number.isFinite(d) && d > 0 ? t('a11y.timeOf', { c: fmtClock(c), d: fmtClock(d) }) : fmtClock(c));
}
media.addEventListener('timeupdate', () => { const n = Date.now(); if (n - valT > 500) { valT = n; paintSliderText(); } });
media.addEventListener('loadedmetadata', paintSliderText);
const paintVolText = () => el.vol.setAttribute('aria-valuetext', Math.round(+el.vol.value * 100) + ' %');
el.vol.addEventListener('input', paintVolText);
paintVolText();
// The name of a new chapter is announced while playing (the chapter line of the player changes)
let lastChap = '';
new MutationObserver(() => {
  const c = $('#np-chap').textContent;
  if (c && c !== lastChap && !media.paused) announce(t('a11y.chapter', { c }));
  lastChap = c;
}).observe($('#np-chap'), { childList: true, characterData: true, subtree: true });

applyA11y();
