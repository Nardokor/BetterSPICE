#!/usr/bin/env python3
"""Fill the download placeholders of the staged website from the release folder. Run it at the end, when the packages exist.

    python tools/release/site/fill_site_downloads.py --site D:/BetterSPICE-temp/site-staging-120 \\
        --dir "D:/BetterSpice Installer/1.3.0" --version 1.3.0 --date <release day> [--commit <sha>] [--verify] [--dry-run]

What waits for the packages (stage_site.py wrote them):
  [[size:FILE NAME]]   a file size, as "97 MB" (decimal MB, rounded), on the home page download grid and its aria-labels,
                       the update files line, the Linux page table and the Mac page text
  [[date]]             the release date as "12 December 2026": the home hero note, the features lede, the vs-LTspice version
                       row and llms.txt
  update/latest.json and update/latest.json.sig   the signed update feed (version, packages, sizes, checksums, download_base):
                       copied from DIR/site-update (release.py publish and `release.py latest` write it there)
The file names themselves are already in the pages (they follow the build's names). A name the folder does not have is
listed and left as a placeholder, so the deploy check stops; fix the page link or the build, then run again.

SHA256SUMS.txt: the release's checksum file (DIR/SHA256SUMS.txt or SHA256SUMS-full.txt) names every file that is published.
Every file the pages link must be in it, and with --verify each listed file in DIR is hashed and compared. Sizes come from
the files in DIR (the checksum file has none). The result is written to DIR/site-downloads.json (name, size, sha256).
--dry-run changes nothing and prints what it would do.
"""
import argparse
import datetime
import glob
import hashlib
import json
import os
import re
import shutil
import sys

TOKEN = re.compile(r'\[\[size:([^\]]+)\]\]')
LINK = re.compile(r'releases/download/betterspice-v([\d.]+)/([^"\s<>]+)')


def mb(n):
    return f'{round(n / 1e6):,} MB'


def read_sums(folder):
    """{file name: sha256} from every SHA256SUMS*.txt in the folder (and one level below)."""
    out = {}
    for p in glob.glob(os.path.join(folder, 'SHA256SUMS*.txt')) + glob.glob(os.path.join(folder, '*', 'SHA256SUMS*.txt')):
        for line in open(p, encoding='utf-8', errors='replace'):
            m = re.match(r'^([0-9a-fA-F]{64})\s+\*?(.+?)\s*$', line)
            if m:
                out[os.path.basename(m.group(2).replace('\\', '/'))] = m.group(1).lower()
    return out


def index_files(folder):
    out = {}
    for r, _, fs in os.walk(folder):
        if os.sep + 'site-update' in r or os.sep + '.publish' in r:
            continue
        for f in fs:
            out.setdefault(f, os.path.join(r, f))
    return out


def sha256(path):
    h = hashlib.sha256()
    with open(path, 'rb') as fh:
        for b in iter(lambda: fh.read(1 << 22), b''):
            h.update(b)
    return h.hexdigest()


def date_text(iso):
    d = datetime.date.fromisoformat(iso)
    return f'{d.day} {d.strftime("%B %Y")}'


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--site', required=True, help='the staging copy of the site')
    ap.add_argument('--dir', required=True, help='the release folder, for example D:/BetterSpice Installer/1.3.0')
    ap.add_argument('--version', required=True)
    ap.add_argument('--date', default='', help='release date, YYYY-MM-DD (default: date of facts.json for the version)')
    ap.add_argument('--feed', default='', help='folder with latest.json and latest.json.sig (default: DIR/site-update)')
    ap.add_argument('--verify', action='store_true', help='hash every linked file and compare it with the checksum file')
    ap.add_argument('--dry-run', action='store_true')
    a = ap.parse_args()
    site = os.path.normpath(a.site)
    if os.path.basename(site) == 'website-v4' or not os.path.isdir(site):
        sys.exit('--site must be a staging copy, not the site source')
    if not os.path.isdir(a.dir):
        sys.exit(f'{a.dir} does not exist yet: the packages are not built. Nothing changed.')
    iso = a.date
    if not iso:
        here = os.path.dirname(os.path.abspath(__file__))
        facts = json.load(open(os.path.join(here, '..', 'facts.json'), encoding='utf-8'))['releases'][a.version]
        iso = facts['date']
    files = index_files(a.dir)
    sums = read_sums(a.dir)
    pages = [f for f in glob.glob(os.path.join(site, '**', '*.html'), recursive=True) + glob.glob(os.path.join(site, 'llms.txt'))
             if os.sep + 'part' + os.sep not in f and os.sep + 'parts' + os.sep not in f and os.sep + 'manual' + os.sep not in f]
    problems = []
    used = {}

    # every file a page links must exist, and be in the checksum file
    for f in pages:
        s = open(f, encoding='utf-8').read()
        for ver, name in set(LINK.findall(s)):
            if ver != a.version:
                problems.append(f'{os.path.relpath(f, site)}: links version {ver}: {name}')
            if name in ('app.json', 'app.json.sig'):
                continue
            if re.fullmatch(r'SHA256SUMS[\w.-]*\.txt', name):  # a checksum file is not listed in one: it only has to exist
                if name not in files and name != 'SHA256SUMS.txt':
                    problems.append(f'{os.path.relpath(f, site)}: {name} is not in {a.dir}')
                continue
            if name not in files:
                problems.append(f'{os.path.relpath(f, site)}: {name} is not in {a.dir}')
            elif sums and name not in sums:
                problems.append(f'{name} is not in the checksum file')
    for name in sorted({n for f in pages for n in TOKEN.findall(open(f, encoding='utf-8').read())}):
        if name not in files:
            problems.append(f'size: {name} is not in {a.dir}')
        else:
            used[name] = os.path.getsize(files[name])
    if a.verify:
        for name in sorted(used):
            if name in sums:
                got = sha256(files[name])
                if got != sums[name]:
                    problems.append(f'checksum differs: {name}')
            else:
                problems.append(f'no checksum for {name}')

    changed = 0
    for f in pages:
        s = open(f, encoding='utf-8').read()
        o = s
        s = TOKEN.sub(lambda m: mb(used[m.group(1)]) if m.group(1) in used else m.group(0), s)
        s = s.replace('[[date]]', date_text(iso))
        if s != o:
            changed += 1
            if not a.dry_run:
                open(f, 'w', encoding='utf-8', newline='').write(s)

    # the update feed
    feed = a.feed or os.path.join(a.dir, 'site-update')
    lj, ls = os.path.join(feed, 'latest.json'), os.path.join(feed, 'latest.json.sig')
    if os.path.exists(lj) and os.path.exists(ls):
        d = json.load(open(lj, encoding='utf-8'))
        if d.get('version') != a.version:
            problems.append(f'{lj} is version {d.get("version")}, not {a.version}')
        else:
            if not a.dry_run:
                os.makedirs(os.path.join(site, 'update'), exist_ok=True)
                shutil.copy(lj, os.path.join(site, 'update', 'latest.json'))
                shutil.copy(ls, os.path.join(site, 'update', 'latest.json.sig'))
            print(f'update feed: {a.version}, {len(d.get("packages", []))} packages copied to update/')
    else:
        problems.append(f'update feed: {lj} and its .sig are not there yet (release.py publish or `release.py latest` writes them)')

    if not a.dry_run:
        rec = {n: {'size': used[n], 'sha256': sums.get(n, '')} for n in sorted(used)}
        json.dump(rec, open(os.path.join(a.dir, 'site-downloads.json'), 'w', encoding='utf-8'), indent=1)
    left = []
    for f in pages:
        s = open(f, encoding='utf-8').read() if not a.dry_run else ''
        for m in re.finditer(r'\[\[(?:size:[^\]]+|date)\]\]', s):
            left.append(f'{os.path.relpath(f, site)}: {m.group(0)}')
    print(f'{changed} pages filled, {len(used)} file sizes, date {date_text(iso)}{" (dry run)" if a.dry_run else ""}')
    for x in left:
        print('  still a placeholder: ' + x)
    for x in problems:
        print('  PROBLEM: ' + x)
    return 1 if (problems or left) else 0


if __name__ == '__main__':
    sys.exit(main())
