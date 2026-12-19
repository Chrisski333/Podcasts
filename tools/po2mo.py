#!/usr/bin/env python3
"""Compiles the translations of the WordPress plugin (wordpress/mediaverse-podcasts-sync/languages/*.po) into the binary .mo files that
WordPress reads - without gettext being installed. Usage: python3 tools/po2mo.py [file.po ...] (without arguments: all .po files of the
plugin). Supports what the plugin's files use: msgctxt, msgid, msgid_plural, msgstr, msgstr[n] and strings continued over several lines.
The .mo format: a header, two tables (lengths and offsets of the original and of the translated strings, sorted by the original) and the
strings themselves, each followed by a NUL byte; plural forms are separated by NUL, a context precedes its msgid with the byte 0x04."""
import ast, glob, os, struct, sys


def parse(path):
    """Reads a .po file; returns {original: translation} in the encoding of the .mo file (context and plural forms included)"""
    entries, cur, key = {}, {}, None

    def flush():
        if 'msgid' in cur:
            orig = cur['msgid'] + ('\0' + cur['msgid_plural'] if 'msgid_plural' in cur else '')
            if 'msgctxt' in cur:
                orig = cur['msgctxt'] + '\x04' + orig
            forms = [cur[k] for k in sorted((k for k in cur if k.startswith('msgstr')), key=lambda k: int(k[7:-1]) if '[' in k else 0)]
            trans = '\0'.join(forms)
            # (untranslated entries are left out, except the header with the empty msgid)
            if trans.strip('\0') or orig == '':
                entries[orig] = trans
        cur.clear()

    for line in open(path, encoding='utf-8'):
        line = line.strip()
        if not line or line.startswith('#'):
            if not line and cur:
                flush()
            continue
        if line.startswith('"'):
            cur[key] += ast.literal_eval(line)
            continue
        k, _, v = line.partition(' ')
        if k in ('msgctxt', 'msgid') and 'msgstr' in ''.join(cur):
            flush()
        key = k
        cur[key] = ast.literal_eval(v)
    flush()
    return entries


def write_mo(entries, path):
    """Writes the entries as a .mo file (little endian, format revision 0)"""
    keys = sorted(entries)
    ids = b''.join(k.encode('utf-8') + b'\0' for k in keys)
    strs = b''.join(entries[k].encode('utf-8') + b'\0' for k in keys)
    n = len(keys)
    start = 7 * 4 + 16 * n  # (after the header and the two tables)
    o_tab, t_tab, off = [], [], 0
    for k in keys:
        b = k.encode('utf-8')
        o_tab += [len(b), start + off]
        off += len(b) + 1
    off2 = 0
    for k in keys:
        b = entries[k].encode('utf-8')
        t_tab += [len(b), start + len(ids) + off2]
        off2 += len(b) + 1
    head = struct.pack('<7I', 0x950412DE, 0, n, 7 * 4, 7 * 4 + 8 * n, 0, 0)
    with open(path, 'wb') as f:
        f.write(head + struct.pack('<%dI' % (2 * n), *o_tab) + struct.pack('<%dI' % (2 * n), *t_tab) + ids + strs)


if __name__ == '__main__':
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'wordpress', 'mediaverse-podcasts-sync', 'languages')
    files = sys.argv[1:] or sorted(glob.glob(os.path.join(root, '*.po')))
    for po in files:
        e = parse(po)
        write_mo(e, po[:-3] + '.mo')
        print('%s: %d entries' % (os.path.basename(po), len(e) - 1))
