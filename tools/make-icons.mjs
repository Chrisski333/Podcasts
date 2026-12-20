// Creates every icon of the program from the vector graphic ui/icon.svg (the single source of the app icon). Each platform gets the
// variant its design rules ask for:
//   Windows, Linux   build/icon.png         1024 x 1024, the rounded square filling the whole picture (transparent corners)
//   macOS            build/icon-mac.png     1024 x 1024 following Apple's icon grid: the rounded square 824 x 824 in the middle with
//                                           the soft drop shadow of the system icons, so that the program looks as large as the other
//                                           programs in the Dock and in the Finder (-> icon.icns)
//   iOS              build/icon-square.png  the full square without rounding and without transparency - iOS rounds the corners
//                                           itself and would fill transparent pixels with black
//   Android          adaptive icon: build/android-bg.png (the gradient), build/android-fg.png (the white logo inside the safe zone,
//                                           which every launcher mask - circle, squircle, rounded square - leaves visible) and
//                                           build/android-mono.png (the logo for the themed icons of Android 13+); the legacy icons
//                                           (ic_launcher.png, ic_launcher_round.png) come from the rounded icon
// 'tauri icon' then turns them into all sizes and formats (src-tauri/icons: PNG sizes, .ico, .icns, Windows Store logos, Android and
// iOS icons). Run with: npm run icons
import { Resvg } from '@resvg/resvg-js';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const svg = fs.readFileSync(path.join(root, 'ui', 'icon.svg'), 'utf8');
const out = path.join(root, 'build');
fs.mkdirSync(out, { recursive: true });

// The parts of ui/icon.svg, found by their ids: the gradient definition, the rounded background and the white logo
const pick = (re, what) => { const m = svg.match(re); if (!m) throw new Error(`ui/icon.svg: ${what} not found`); return m[0]; };
const defs = pick(/<defs>[\s\S]*?<\/defs>/, '<defs>');
const bgPath = pick(/<path id="bg"[^>]*\/>/, 'the path "bg"');
const glyph = pick(/<g id="glyph"[\s\S]*?<\/g>/, 'the group "glyph"');
// Coordinates of the artwork: the square spans x -3.8 .. 9996.2 and y 3.8 .. 10003.8 (see the viewBox of ui/icon.svg),
// the logo x 996.2 .. 8996.2 and y 2503.8 .. 7503.8
const X0 = -3.8, Y0 = 3.8, GX = 996.2, GY = 2503.8, GW = 8000, GH = 5000;
const CX = X0 + 5000, CY = Y0 + 5000;

// Renders an SVG document to a PNG of size x size pixels
const png = (src, size = 1024) => new Resvg(src, { fitTo: { mode: 'width', value: size } }).render().asPng();
// Builds an SVG document in the coordinates of the artwork from the given body (and optional additional definitions)
const doc = (body, extraDefs = '') =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${X0} ${Y0} 10000 10000">${defs.replace('</defs>', extraDefs + '</defs>')}${body}</svg>`;
// Scales the given SVG content by k around the point (fx, fy) and moves that point to the center of the picture
const around = (k, fx, fy, body) => `<g transform="translate(${CX} ${CY}) scale(${k}) translate(${-fx} ${-fy})">${body}</g>`;

// Windows / Linux: the icon as it is
fs.writeFileSync(path.join(out, 'icon.png'), png(svg));

// macOS: the 824-pixel icon in the middle of the 1024 canvas with a soft shadow below it (the values of Apple's macOS icon template
// at 1024 px: 28 px blur, 12 px offset down, 50 % black - converted into units of the artwork, of which 10000 are 1024 px)
const u = 10000 / 1024, s = 824 / 1024;
const shadow = `<filter id="sh" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="0" dy="${(12 * u) / s}" ` +
  `stdDeviation="${(14 * u) / s}" flood-color="#000" flood-opacity="0.5"/></filter>`;
fs.writeFileSync(path.join(out, 'icon-mac.png'), png(doc(around(s, CX, CY, `<g filter="url(#sh)">${bgPath}</g>${glyph}`), shadow)));

// iOS: the same picture as a full square (the system rounds it), the gradient reaching into the corners
const square = `<rect x="${X0}" y="${Y0}" width="10000" height="10000" fill="url(#grad)"/>`;
fs.writeFileSync(path.join(out, 'icon-square.png'), png(doc(square + glyph)));

// Android adaptive icon (108 x 108 dp, of which a circle of 66 dp in the middle is visible with every mask): background = the
// gradient, foreground = the logo scaled so that its diagonal fits into that circle with a little air (diagonal = 58 % of the width)
const k = (0.58 * 10000) / Math.hypot(GW, GH);
const fg = doc(around(k, GX + GW / 2, GY + GH / 2, glyph));
fs.writeFileSync(path.join(out, 'android-bg.png'), png(doc(square)));
fs.writeFileSync(path.join(out, 'android-fg.png'), png(fg));
fs.writeFileSync(path.join(out, 'android-mono.png'), png(fg));
// Manifest for 'tauri icon' (bg_color: the middle of the gradient, the iOS fill color and the Android background color)
fs.writeFileSync(path.join(out, 'icons.json'), JSON.stringify({
  default: 'icon.png', bg_color: '#004d4d', android_bg: 'android-bg.png', android_fg: 'android-fg.png', android_fg_scale: 100,
  android_monochrome: 'android-mono.png',
}, null, 2));

// All formats for the platforms (npx: the Tauri CLI of devDependencies). The main run writes everything into src-tauri/icons; the
// macOS and iOS variants are generated into fresh temporary folders, and their files are copied over the matching ones.
const icons = path.join(root, 'src-tauri', 'icons');
const tauri = (src, dir) => execFileSync('npx', ['tauri', 'icon', src, '-o', dir], { cwd: root, stdio: 'inherit' });
tauri(path.join(out, 'icons.json'), icons);
const mac = fs.mkdtempSync(path.join(out, 'mac-'));
tauri(path.join(out, 'icon-mac.png'), mac);
fs.copyFileSync(path.join(mac, 'icon.icns'), path.join(icons, 'icon.icns'));
const ios = fs.mkdtempSync(path.join(out, 'ios-'));
tauri(path.join(out, 'icon-square.png'), ios);
for (const f of fs.readdirSync(path.join(ios, 'ios'))) fs.copyFileSync(path.join(ios, 'ios', f), path.join(icons, 'ios', f));
for (const d of [mac, ios]) fs.rmSync(d, { recursive: true, force: true });

// Cover placeholder (ui/styles.css, variable --logo): the white parts of the placeholder template - a square frame and the logo of the
// app icon - as a mask image; the CSS paints the gradient of the color scheme below it. Layout of the template (15000 units): frame
// outside 2000 .. 13000, 500 thick, the logo in its original size moved by 2500 to the right and down, which centers it in the frame.
const mask = `<svg xmlns='http://www.w3.org/2000/svg' viewBox='-1.47 1.47 15000 15000' fill-rule='evenodd'>` +
  `<path d='M1998.53 2001.46h11000v11000h-11000zm500 500.01h10000v10000h-10000z'/>` +
  `<g transform='translate(2500 2500)'>${glyph.replace(/<!--[\s\S]*?-->/g, '').replace(/<g[^>]*>|<\/g>/g, '').replace(/"/g, "'").replace(/\s+/g, ' ').trim()}</g></svg>`;
const css = path.join(root, 'ui', 'styles.css');
const cssText = fs.readFileSync(css, 'utf8');
const logoLine = /^( *--logo: )url\("data:image\/svg\+xml,[^"]*"\);$/m;
if (!logoLine.test(cssText)) throw new Error('ui/styles.css: the line "--logo: url(...)" not found');
fs.writeFileSync(css, cssText.replace(logoLine, (_, pre) => `${pre}url("data:image/svg+xml,${encodeURIComponent(mask).replace(/%2C/g, ',').replace(/%3D/g, '=').replace(/%2F/g, '/')}");`));

// Android legacy round icon (launchers before Android 8): 'tauri icon' cuts a circle out of the rounded icon, which clips the logo -
// instead a gradient circle with the logo scaled into it (diagonal = 78 % of the diameter), in the size of each density
const round = doc(`<circle cx="${CX}" cy="${CY}" r="5000" fill="url(#grad)"/>` + around((0.78 * 10000) / Math.hypot(GW, GH), GX + GW / 2, GY + GH / 2, glyph));
for (const [d, px] of Object.entries({ mdpi: 48, hdpi: 72, xhdpi: 96, xxhdpi: 144, xxxhdpi: 192 }))
  fs.writeFileSync(path.join(icons, 'android', `mipmap-${d}`, 'ic_launcher_round.png'), png(round, px));
// The background color resource is not referenced any more (the background is the picture ic_launcher_background), but 'tauri icon'
// leaves it as it was - keep it matching the icon
fs.writeFileSync(path.join(icons, 'android', 'values', 'ic_launcher_background.xml'),
  '<?xml version="1.0" encoding="utf-8"?>\n<resources>\n  <color name="ic_launcher_background">#004D4D</color>\n</resources>');
console.log('Icons written to build/ and src-tauri/icons/');
