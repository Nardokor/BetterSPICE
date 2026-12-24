"""Remap links from the site pages into the 0.8.0 online manual / PDF onto the 0.8.1 manual.
Old pages: D:/BetterSPICE-temp/agents/manual100/before/manual, new pages: website-v4/manual.
Matches chapters by title and sections by heading text; PDF page numbers come from the new PDF's bookmarks."""
import glob, os, re, sys, html as H
import pymupdf

import os
SITE = os.environ['SITE_ROOT'].replace(chr(92), '/').rstrip('/')
OLD = os.environ['MANUAL_WORK'].replace(chr(92), '/').rstrip('/') + '/before/manual'
NEW = SITE + '/manual'
PDF = sys.argv[1] if len(sys.argv) > 1 else os.environ['MANUAL_WORK'].replace(chr(92), '/').rstrip('/') + '/BetterSPICE-User-Manual-web.pdf'
WRITE = '--write' in sys.argv


def norm(t):
    t = H.unescape(re.sub(r'<[^>]+>', '', t))
    return re.sub(r'[^a-z0-9]+', ' ', t.lower()).strip()


def scan(d):
    pages = {}
    for f in glob.glob(d + '/*.html'):
        s = open(f, encoding='utf-8').read()
        name = os.path.basename(f)
        m = re.search(r'<h1[^>]*>(.*?)</h1>', s, re.S)
        title = norm(m.group(1)) if m else norm(re.search(r'<title>(.*?)</title>', s).group(1))
        secs = {}
        for sm in re.finditer(r'<h[34][^>]*\bid="([a-z0-9-]+)"[^>]*>(.*?)</h[34]>', s, re.S):
            secs[sm.group(1)] = norm(re.sub(r'<span class="hn">.*?</span>', '', sm.group(2)))
        pages[name] = (title, secs)
    return pages


old, new = scan(OLD), scan(NEW)
by_title = {v[0]: k for k, v in new.items()}
toc = pymupdf.open(PDF).get_toc()
toc_n = [(norm(re.sub(r'^[0-9.]+', '', t)), p) for _, t, p in toc]


def pdf_page(title, chapter=None):
    start = 0
    if chapter:
        for i, (t, p) in enumerate(toc_n):
            if t == chapter or t.endswith(' ' + chapter) or t.startswith(chapter):
                start = i
                break
    for t, p in toc_n[start:]:
        if t == title or t.endswith(' ' + title) or t.startswith(title):
            return p
    return None


miss = []


MANUAL = {}


def map_link(f, anchor):
    if (f, anchor) in MANUAL:
        nf, na = MANUAL[(f, anchor)]
        t = new[nf][1].get(na) if na else new[nf][0]
        return nf, na, pdf_page(t, new[nf][0]) or pdf_page(new[nf][0])
    if f not in old:
        return f, anchor, None
    t, secs = old[f]
    nf = by_title.get(t)
    if not nf:
        miss.append(f'{f} ({t})')
        return f, anchor, None
    na, stitle = None, None
    if anchor:
        stitle = secs.get(anchor)
        nsecs = new[nf][1]
        na = next((k for k, v in nsecs.items() if v == stitle), None)
        if not na:
            miss.append(f'{f}#{anchor} ({stitle})')
            na = None
    page = pdf_page(new[nf][1].get(na) or stitle, new[nf][0]) if stitle else pdf_page(new[nf][0])
    if page is None and stitle:
        page = pdf_page(t)
    return nf, na, page


changed = {}
for page in glob.glob(SITE + '/*.html'):
    s = open(page, encoding='utf-8', newline='').read()
    o = s

    # a feature row: manual link, its "Manual NN.k Title" label, then a PDF link with a page number
    def row(m):
        blk = m.group(0)
        lm = re.search(r'manual/(s\d+|p\d+|[a-z-]+)\.html(?:#([a-z0-9-]+))?', blk)
        if not lm:
            return blk
        nf, na, pg = map_link(lm.group(1) + '.html', lm.group(2))
        newlink = 'manual/@@' + nf + ('#' + na if na else '')
        blk = blk.replace(lm.group(0), newlink)
        if na:
            num = na[1:].replace('-', '.')
            blk = re.sub(r'Manual \d+(\.\d+)?(?:\.html)*', 'Manual ' + num, blk)
        elif nf.startswith('s'):
            blk = re.sub(r'Manual \d+(\.\d+)?(?:\.html)*', 'Manual ' + nf[1:].removesuffix('.html'), blk)
        if pg:
            blk = re.sub(r'#page=\d+', '#page=%d' % pg, blk)
            blk = re.sub(r'PDF, page \d+', 'PDF, page %d' % pg, blk)
        return blk
    s = re.sub(r'<li id="f-[a-z]+-\d+".*?</li>', row, s, flags=re.S)

    # the "Manual NN.k" label in the row summary (outside the <p class="m">) is handled above as it is in the same <li>
    # any other manual link on the page
    def other(m):
        nf, na, pg = map_link(m.group(1) + '.html', m.group(2))
        return 'manual/@@' + nf + ('#' + na if na else '')
    s = re.sub(r'manual/(s\d+|p\d+)\.html(?:#([a-z0-9-]+))?', other, s)
    s = s.replace('manual/@@', 'manual/')
    if s != o:
        changed[page] = s

for p, s in changed.items():
    print('changes', os.path.basename(p))
    if WRITE:
        open(p, 'w', encoding='utf-8', newline='').write(s)
print('unmatched:', sorted(set(miss)))
print('pdf pages', len(toc), 'bookmarks')
