// Creates every icon of the program from the vector graphic ui/icon.svg (the single source of the app icon):
//   build/icon.png      1024 x 1024, the icon filling the whole picture (Windows, Linux, Android)
//   build/icon-mac.png  1024 x 1024 with the margin Apple's design rules ask for (the icon itself 824 x 824 in the middle), so that the
//                       program looks as large as the other programs in the Dock and in the Finder
// Then 'tauri icon' turns them into all sizes and formats the platforms need (src-tauri/icons: PNG sizes, .ico, .icns, Android and iOS
// icons); the macOS file icon.icns is made from icon-mac.png. Run with: npm run icons
import { Resvg } from '@resvg/resvg-js';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const svg = fs.readFileSync(path.join(root, 'ui', 'icon.svg'), 'utf8');
const out = path.join(root, 'build');
fs.mkdirSync(out, { recursive: true });

// Renders the SVG with the given size of the icon on a transparent canvas of 1024 x 1024 pixels
function render(size) {
  const inner = new Resvg(svg, { fitTo: { mode: 'width', value: size } }).render().asPng();
  if (size === 1024) return inner;
  const m = (1024 - size) / 2;
  // (the margin: the rendered icon is embedded into a larger SVG and rendered once more)
  const wrap = `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="1024" height="1024">` +
    `<image x="${m}" y="${m}" width="${size}" height="${size}" xlink:href="data:image/png;base64,${Buffer.from(inner).toString('base64')}"/></svg>`;
  return new Resvg(wrap).render().asPng();
}
fs.writeFileSync(path.join(out, 'icon.png'), render(1024));
fs.writeFileSync(path.join(out, 'icon-mac.png'), render(824));

// All formats for the platforms (npx: the Tauri CLI of devDependencies)
const icons = path.join(root, 'src-tauri', 'icons');
const tauri = (src, dir) => execFileSync('npx', ['tauri', 'icon', src, '-o', dir], { cwd: root, stdio: 'inherit' });
tauri(path.join(out, 'icon.png'), icons);
const tmp = fs.mkdtempSync(path.join(out, 'mac-'));
tauri(path.join(out, 'icon-mac.png'), tmp);
fs.copyFileSync(path.join(tmp, 'icon.icns'), path.join(icons, 'icon.icns'));
fs.rmSync(tmp, { recursive: true, force: true });
console.log('Icons written to build/ and src-tauri/icons/');
