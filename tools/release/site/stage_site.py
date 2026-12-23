#!/usr/bin/env python3
"""Stage the website for a release: the version, the date, the example count and the download sizes of one staging copy.

    python tools/release/site/stage_site.py --site D:/BetterSPICE-temp/site-staging-130 --from 1.2.0 --to 1.3.0 [--examples 1,000 1,002]

Works on a COPY of the site (never the design mockup, never live). Run it once on a copy that still says --from.
  1. "<from>, 6 December 2026" style dates become [[date]] (fill_site_downloads.py writes the release date).
  2. Every other <from> in the top pages, calculators/ and llms.txt becomes <to>, then the file names are <to> names.
  3. Every size of a release file ("97 MB" next to a link to it) becomes [[size:FILE NAME]].
  4. --examples OLD NEW changes the example count where the pages state it as a count.
  5. --manual-pages OLD NEW changes the manual page count (the web PDF's pages; the voice check W7 compares it).
Nothing is deployed. The chrome (badge, notice, footer, JSON-LD) is sync_chrome.py with SITE_ROOT set to the copy.
Prints every change count, and every MB figure and every old version it left, so they can be read.
"""
import argparse
import glob
import os
import re
import sys

REL = re.compile(r'releases/download/betterspice-v[\d.]+/([^"/]+)')


def pages(site):
    out = [f for f in glob.glob(os.path.join(site, '*.html'))]
    out += glob.glob(os.path.join(site, 'calculators', '*.html'))
    out += [os.path.join(site, n) for n in ('llms.txt',) if os.path.exists(os.path.join(site, n))]
    return sorted(out)


def size_tokens(s):
    """MB figures that belong to a release file become [[size:FILE]]. Returns (text, count)."""
    n = 0

    def tok(asset):
        return '[[size:' + asset + ']]'

    # 1. download rows on the home page: the figure in the row, its aria-label and its link all belong to the row's file
    def row(m):
        nonlocal n
        block = m.group(0)
        a = REL.search(block)
        if not a:
            return block
        new, k = re.subn(r'[\d,]+ MB', tok(a.group(1)), block)
        n += k
        return new
    s = re.sub(r'<div class="row">.*?</a></div>', row, s, flags=re.S)

    # 2. "<a href=release file ...>text, 97 MB</a>" (Linux table)
    def link(m):
        nonlocal n
        n += 1
        return m.group(1) + tok(m.group(2)) + m.group(4)
    s = re.sub(r'(<a [^>]*href="[^"]*?releases/download/betterspice-v[\d.]+/([^"/]+)"[^>]*>[^<]*?(?:<code>[^<]*</code>)?[^<]*?)([\d,]+ MB)(</a>)', link, s)

    # 3. "<a href=release file>name</a> (93 MB)" (the update files line)
    def after(m):
        nonlocal n
        n += 1
        return m.group(1) + '(' + tok(m.group(2)) + ')'
    s = re.sub(r'(<a [^>]*href="[^"]*?releases/download/betterspice-v[\d.]+/([^"/]+)"[^>]*>[^<]*</a> )\([\d,]+ MB\)', after, s)
    return s, n


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--site', required=True)
    ap.add_argument('--from', dest='frm', default='1.2.0')
    ap.add_argument('--to', default='1.3.0')
    ap.add_argument('--old-date', default='12 December 2026', help='the release date text of --from, as the pages show it')
    ap.add_argument('--examples', nargs=2, metavar=('OLD', 'NEW'), help='example count as the pages write it, for example 1,000 1,002')
    ap.add_argument('--manual-pages', nargs=2, metavar=('OLD', 'NEW'), help='the manual page count the pages state (the PDF page count), for example 715 725')
    ap.add_argument('--mac-dmg', default='', help='file name of the Mac .dmg, for the sizes the Mac page states in prose')
    a = ap.parse_args()
    site = os.path.normpath(a.site)
    if os.path.basename(site) in ('website-v4',) or not os.path.isdir(site):
        sys.exit('--site must be a staging copy, not the site source')
    frm, to = a.frm, a.to
    tot = {'date': 0, 'version': 0, 'size': 0, 'examples': 0}
    for f in pages(site):
        s = open(f, encoding='utf-8').read()
        o = s
        # 1. the release date
        s, k = re.subn(re.escape(frm) + r'(, | of )' + re.escape(a.old_date), lambda m: frm + m.group(1) + '[[date]]', s)
        tot['date'] += k
        # 2. the version, in text, links and file names
        k = len(re.findall(re.escape(frm), s))
        s = s.replace(frm, to)
        tot['version'] += k
        # 3. sizes
        if os.path.basename(f) == 'circuit-simulator-mac.html':
            dmg = a.mac_dmg or f'BetterSPICE-{to}-macOS-arm64.dmg'
            pkg = f'BetterSPICE-{to}-macOS-arm64-Full.pkg'
            s, k1 = re.subn(r'(\.dmg</code> of |\.dmg with the app alone, |<code>\.dmg</code>, )[\d,]+ MB', lambda m: m.group(1) + '[[size:' + dmg + ']]', s)
            s, k2 = re.subn(r'(full installer of |Full installer with the app and the vendor model library, |full installer, )[\d,]+ MB', lambda m: m.group(1) + '[[size:' + pkg + ']]', s)
            tot['size'] += k1 + k2
        if os.path.basename(f) == 'spice-simulator-linux.html':
            s, k = re.subn(r'(Signed patch of the changed files, )[\d,]+ MB', lambda m: m.group(1) + f'[[size:BetterSPICE-{to}-Linux-deb-Patch]]', s)
            tot['size'] += k
        s, k = size_tokens(s)
        tot['size'] += k
        # 4. the example count where a page states it as a count (never "992 of 1,000", a measured figure, nor a dated line)
        if a.examples:
            old, new = a.examples
            for pat in (old + '</h3><p>example circuits', 'Nearly all of the ' + old + ' examples', '>' + old + ' circuits, with every part type', 'calculators, ' + old + ' example circuits', '>Examples</div><div class="v">' + old + '<', ' ' + old + ' example circuits to start from'):
                k = s.count(pat)
                s = s.replace(pat, pat.replace(old, new))
                tot['examples'] += k
        if a.manual_pages:
            old, new = a.manual_pages
            for pat in ('A ' + old + '-page manual', 'a ' + old + '-page manual', '<div class="v">' + old + '</div>'):
                k = s.count(pat)
                s = s.replace(pat, pat.replace(old, new))
                tot['manual pages'] = tot.get('manual pages', 0) + k
        if s != o:
            open(f, 'w', encoding='utf-8', newline='').write(s)
    print('changes:', tot)
    # what is left, to read
    left = []
    for f in pages(site):
        for i, line in enumerate(open(f, encoding='utf-8').read().split('\n'), 1):
            for m in re.finditer(r'.{0,50}(?:\b[\d,]+ MB\b|' + re.escape(frm) + r').{0,40}', line):
                left.append(f'{os.path.relpath(f, site)}:{i}: {m.group(0)}')
    print(f'{len(left)} MB figures or old versions left:')
    for x in left:
        print('  ' + x)


if __name__ == '__main__':
    main()
