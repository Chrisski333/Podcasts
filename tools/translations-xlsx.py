#!/usr/bin/env python3
"""Writes docs/translations.xlsx: an overview of every translation of AUTEVICO Mediaverse Podcasts - the texts of the program
(ui/i18n-*.js), the help (ui/help.js) and the WordPress plugin (wordpress/mediaverse-podcasts-sync/languages/*.po).

Usage: python3 tools/translations-xlsx.py   (or: npm run translations). Needs Node.js (reads the translation files of the UI) and
openpyxl (pip install openpyxl). The workflow .github/workflows/translations.yml runs it on every push that changes a translation and
commits the updated file.

Everything is derived from the sources, so a new language or a new text appears without changes here:
- the languages and their order: LANG_ORDER in ui/app.js; their German names come from Intl.DisplayNames
- the texts: the keys of the English dictionary; the help topics: window.HELP; the plugin: the template (.pot) and every .po file
Sheets (in German, like the user's working language): "Übersicht" (counts per language, as formulas over the other sheets - Excel
calculates them when the file is opened), "App-Texte", "Hilfe", "WordPress-Plugin".

The file is only rewritten when its content changes: a fingerprint (SHA-256) of all source data and of this script is stored in the
document properties (field "description"); if the existing file carries the same fingerprint, it is left alone. (Comparing the bytes
would not do: the XML that openpyxl writes depends on the installed libraries, e.g. whether lxml is present.) So the workflow only
commits when a translation changed."""
import hashlib
import io
import json
import re
import subprocess
import zipfile
from pathlib import Path

from openpyxl import Workbook
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.utils import get_column_letter

ROOT = Path(__file__).resolve().parent.parent
UI = ROOT / 'ui'
PO_DIR = ROOT / 'wordpress' / 'mediaverse-podcasts-sync' / 'languages'
OUT = ROOT / 'docs' / 'translations.xlsx'

# ---------- read the sources ----------
# The translation files of the UI are plain scripts that fill window.I18N / window.HELP; Node runs them with a stand-in for window
# and prints the result together with LANG_ORDER (from app.js) and the German names of the languages.
NODE = r"""
const fs = require('fs'), path = require('path'), ui = process.argv[1];
global.window = {};
for (const f of fs.readdirSync(ui).filter((f) => /^i18n-.*\.js$/.test(f)).sort().concat('help.js')) require(path.join(ui, f));
const order = eval(fs.readFileSync(path.join(ui, 'app.js'), 'utf8').match(/const LANG_ORDER = (\[[^\]]*\])/)[1]);
const dn = new Intl.DisplayNames(['de'], { type: 'language' });
const names = Object.fromEntries(order.map((l) => [l, dn.of(l === 'no' ? 'nb' : l)]));
process.stdout.write(JSON.stringify({ i18n: window.I18N, help: window.HELP, order, names }));
"""
data = json.loads(subprocess.run(['node', '-e', NODE, str(UI)], check=True, capture_output=True, text=True).stdout)
I18N, HELP, LANGS, NAMES = data['i18n'], data['help'], data['order'], data['names']
# (Intl names Norwegian Bokmål for 'nb'; the program calls the language just Norwegian)
NAMES = {l: ('Norwegisch' if l == 'no' else n) for l, n in NAMES.items()}
VERSION = json.loads((ROOT / 'src-tauri' / 'tauri.conf.json').read_text(encoding='utf-8'))['version']


def parse_po(path):
    """Entries of a .po/.pot file as [(original, translation)]; plural forms joined with ' | ' (header entry skipped)"""
    un = lambda s: s.replace('\\"', '"').replace('\\n', '\n').replace('\\\\', '\\')
    entries = []
    for block in path.read_text(encoding='utf-8').split('\n\n'):
        m = re.search(r'^msgid "(.*)"$', block, re.M)
        if not m or not m.group(1):
            continue
        mp = re.search(r'^msgid_plural "(.*)"$', block, re.M)
        forms = re.findall(r'^msgstr(?:\[\d+\])? "(.*)"$', block, re.M)
        entries.append((un(m.group(1)) + (' | ' + un(mp.group(1)) if mp else ''), ' | '.join(un(s) for s in forms if s)))
    return entries


# The plugin's .po file of each app language: by the 'Language' line of the file (nb_NO belongs to 'no'); English is the original
PO = {}
for f in sorted(PO_DIR.glob('*.po')):
    m = re.search(r'"Language: ([A-Za-z_]+)\\n"', f.read_text(encoding='utf-8'))
    if m:
        code = m.group(1).split('_')[0].lower()
        PO['no' if code in ('nb', 'nn') else code] = (m.group(1), dict(parse_po(f)))
PLUGIN_SRC = parse_po(PO_DIR / 'mediaverse-podcasts-sync.pot')
PLUGIN_LANGS = [l for l in LANGS if l in PO]

# Fingerprint of everything the workbook is made of (see the docstring)
FINGERPRINT = hashlib.sha256(json.dumps([data, VERSION, PO, PLUGIN_SRC, Path(__file__).read_text(encoding='utf-8')],
                                        sort_keys=True, ensure_ascii=False).encode('utf-8')).hexdigest()


def stored_fingerprint():
    """The fingerprint in the existing docs/translations.xlsx (None if there is no file or none in it)"""
    try:
        with zipfile.ZipFile(OUT) as z:
            m = re.search(rb'<dc:description[^>]*>([0-9a-f]{64})</dc:description>', z.read('docProps/core.xml'))
        return m and m.group(1).decode()
    except (OSError, KeyError, zipfile.BadZipFile):
        return None


if stored_fingerprint() == FINGERPRINT:
    print(f'{OUT.relative_to(ROOT)} is up to date')
    raise SystemExit(0)

# ---------- workbook ----------
FONT = 'Arial'
HEAD_FONT = Font(name=FONT, bold=True, color='FFFFFF')
HEAD_FILL = PatternFill('solid', start_color='006666')       # petrol, the color of the app icon
TEXT = Font(name=FONT, size=10)
KEY = Font(name=FONT, size=10, color='555555')
LINE = Border(bottom=Side(style='thin', color='D0D0D0'))
WRAP = Alignment(wrap_text=True, vertical='top')


def header(ws, titles, widths):
    """Header row (petrol, white, fixed while scrolling) and the column widths"""
    for c, (t, w) in enumerate(zip(titles, widths), 1):
        cell = ws.cell(row=1, column=c, value=t)
        cell.font, cell.fill, cell.alignment = HEAD_FONT, HEAD_FILL, Alignment(vertical='center', wrap_text=True)
        ws.column_dimensions[get_column_letter(c)].width = w
    ws.row_dimensions[1].height = 30
    ws.freeze_panes = 'B2'


def text_cell(ws, r, c, value, font=TEXT):
    cell = ws.cell(row=r, column=c, value=value)
    cell.font, cell.alignment, cell.border = font, WRAP, LINE


def plural(v):
    """A text of the UI; plural texts (objects by Intl.PluralRules category) one form per line with its category"""
    return v if isinstance(v, str) or v is None else '\n'.join(f'{k}: {t}' for k, t in v.items())


def help_topic(t):
    """A help topic: title (upper case), paragraphs, lists as bullet points"""
    parts = [t[0].upper()] + ['\n'.join('• ' + x for x in p) if isinstance(p, list) else p for p in t[1:]]
    return '\n\n'.join(parts)


wb = Workbook()
ov = wb.active
ov.title = 'Übersicht'

# App texts: one row per key (in the order of the English dictionary), one column per language
ws = wb.create_sheet('App-Texte')
keys = [k for k in I18N['en'] if k != '_name']
header(ws, ['Schlüssel'] + [f'{NAMES[l]} ({l})' for l in LANGS], [26] + [42] * len(LANGS))
for r, k in enumerate(keys, 2):
    text_cell(ws, r, 1, k, KEY)
    for c, l in enumerate(LANGS, 2):
        text_cell(ws, r, c, plural(I18N.get(l, {}).get(k)))
ws.auto_filter.ref = f'A1:{get_column_letter(len(LANGS) + 1)}{len(keys) + 1}'

# Help: one row per topic (as many as the English help has)
wh = wb.create_sheet('Hilfe')
topics = len(HELP['en'])
header(wh, ['Nr.'] + [f'{NAMES[l]} ({l})' for l in LANGS], [6] + [60] * len(LANGS))
for r in range(topics):
    text_cell(wh, r + 2, 1, r + 1)
    for c, l in enumerate(LANGS, 2):
        h = HELP.get(l, [])
        text_cell(wh, r + 2, c, help_topic(h[r]) if r < len(h) else None)

# WordPress plugin: one row per text of the template (.pot), the English original first
ww = wb.create_sheet('WordPress-Plugin')
header(ww, ['Original (Englisch)'] + [f'{NAMES[l]} ({PO[l][0]})' for l in PLUGIN_LANGS], [50] * (len(PLUGIN_LANGS) + 1))
for r, (orig, _) in enumerate(PLUGIN_SRC, 2):
    text_cell(ww, r, 1, orig)
    for c, l in enumerate(PLUGIN_LANGS, 2):
        text_cell(ww, r, c, PO[l][1].get(orig) or None)

# Overview: the counts are formulas over the other sheets, the totals row below the languages
ov['A1'] = f'Übersetzungen – AUTEVICO Mediaverse Podcasts {VERSION}'
ov['A1'].font = Font(name=FONT, bold=True, size=14, color='006666')
ov['A2'] = ('Automatisch erzeugt aus ui/i18n-*.js, ui/help.js und den .po-Dateien des WordPress-Plugins (tools/translations-xlsx.py). '
            'Die Zahlen werden per Formel aus den Tabellenblättern gezählt.')
ov['A2'].font = Font(name=FONT, size=10, italic=True, color='555555')
titles = ['Sprache', 'Code', 'Eigenname', 'App-Texte', 'App vollständig', 'Hilfe-Themen', 'Hilfe vollständig', 'Plugin-Texte',
          'Plugin vollständig']
for c, (t, w) in enumerate(zip(titles, [18, 8, 16, 12, 16, 14, 16, 13, 18]), 1):
    cell = ov.cell(row=4, column=c, value=t)
    cell.font, cell.fill = HEAD_FONT, HEAD_FILL
    ov.column_dimensions[get_column_letter(c)].width = w
first, total = 5, 5 + len(LANGS) + 1               # language rows, then one empty row, then the totals
last_key, last_topic, last_po = len(keys) + 1, topics + 1, len(PLUGIN_SRC) + 1
for r, l in enumerate(LANGS, first):
    col = get_column_letter(LANGS.index(l) + 2)
    row = [NAMES[l], l, I18N.get(l, {}).get('_name', ''),
           f"=COUNTA('App-Texte'!{col}2:{col}{last_key})", f'=IF(D{r}=$D${total},"ja","nein")',
           f'=COUNTA(Hilfe!{col}2:{col}{last_topic})', f'=IF(F{r}=$F${total},"ja","nein")']
    if l in PO:
        pc = get_column_letter(PLUGIN_LANGS.index(l) + 2)
        row += [f"=COUNTA('WordPress-Plugin'!{pc}2:{pc}{last_po})", f'=IF(H{r}=$H${total},"ja","nein")']
    else:
        row += ['Original' if l == 'en' else 0, '–' if l == 'en' else 'nein']
    for c, v in enumerate(row, 1):
        ov.cell(row=r, column=c, value=v).font = TEXT
ov.cell(row=total, column=1, value='Anzahl Texte gesamt').font = Font(name=FONT, bold=True, size=10)
for col, v in (('D', f"=COUNTA('App-Texte'!A2:A{last_key})"), ('F', f'=COUNTA(Hilfe!A2:A{last_topic})'),
               ('H', f"=COUNTA('WordPress-Plugin'!A2:A{last_po})")):
    ov[f'{col}{total}'] = v
    ov[f'{col}{total}'].font = Font(name=FONT, bold=True, size=10)
ov.cell(row=total + 2, column=1, value='Mehrzahlformen stehen untereinander mit ihrer Kategorie (zero, one, two, few, many, other); im Plugin '
        'sind sie durch „|“ getrennt.').font = Font(name=FONT, size=9, italic=True, color='555555')

# Excel calculates the formulas when the file is opened (openpyxl stores no results)
wb.calculation.fullCalcOnLoad = True

# ---------- deterministic file ----------
# openpyxl stamps the current time into docProps/core.xml and the zip entries; both are replaced by a fixed date, so that a rewrite
# with the same libraries gives the same bytes.
FIXED = '2020-01-01T00:00:00Z'
wb.properties.creator = 'tools/translations-xlsx.py'
wb.properties.description = FINGERPRINT
buf = io.BytesIO()
wb.save(buf)
out = io.BytesIO()
with zipfile.ZipFile(io.BytesIO(buf.getvalue())) as src, zipfile.ZipFile(out, 'w', zipfile.ZIP_DEFLATED) as dst:
    for info in src.infolist():
        content = src.read(info.filename)
        if info.filename == 'docProps/core.xml':
            content = re.sub(rb'(<dcterms:(?:created|modified)[^>]*>)[^<]*', lambda m: m.group(1) + FIXED.encode(), content)
        dst.writestr(zipfile.ZipInfo(info.filename, date_time=(2020, 1, 1, 0, 0, 0)), content, zipfile.ZIP_DEFLATED)
OUT.parent.mkdir(parents=True, exist_ok=True)
OUT.write_bytes(out.getvalue())
print(f'{OUT.relative_to(ROOT)} written: {len(LANGS)} languages, {len(keys)} texts, {topics} help topics, {len(PLUGIN_SRC)} plugin texts')
