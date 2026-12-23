#!/usr/bin/env python3
"""Hand-read datasheet figures of encrypted regulators, converters and voltage detectors -> facts for the live stand-ins.

`encrypted_figures.json` holds figures read from the maker's PDF tables, one group per datasheet and pin family. A PDF
table often comes apart in extracted text, so a rule cannot read it: the figures are read on the rendered page, and this
tool checks that the text printed for each figure stands on the page it names and takes the line from there.

A figure passes only when the PDF is the one it was read from (sha256) and its printed text is on its page. The tool
stops on the first list of failures and writes nothing. A figure the datasheet does not give stays out, with its reason
under `missing`.

Usage (the PDFs under DIR/<maker>/<name>.pdf as named in the file's `docs`, each with its public address):
  python -I tools/model-index/encrypted_figures.py --pdf DIR --facts crates/bs-models/src/equiv_multi/encrypted_facts.json
  ... --check   compares without writing
"""
import argparse, hashlib, json, os, re, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
FIGURES = os.path.join(HERE, 'encrypted_figures.json')


def part_figures(group, part):
    """The figures of one part: the group's shared ones without the dropped ones, then its own."""
    drop = set(part.get('drop', ()))
    out = {k: v for k, v in group['values'].items() if k not in drop}
    out.update(part['values'])
    return out


def part_missing(group, part):
    """Figure keys the datasheet does not give for this part (reasons stay in the figures file)."""
    have = part_figures(group, part)
    keys = list(group.get('missing', {})) + list(part.get('missing', {}))
    return [k for i, k in enumerate(keys) if k not in keys[:i] and k not in have]


def token_line(page, token):
    """1-based line of `page` (text) that holds the printed token, else None. A number never matches inside a longer one.
    `=500` is a line with nothing else on it: the value of a row the text export broke up."""
    if token.startswith('='):
        return next((i for i, line in enumerate(page.split('\n'), 1) if line.strip() == token[1:]), None)
    pat = r'\s*'.join(re.escape(w) for w in token.split())
    if token[0].isdigit():
        pat = r'(?<![\d.])' + pat
    if token[-1].isdigit():
        pat += r'(?!\d)(?!\.\d)'
    for i, line in enumerate(page.split('\n'), 1):
        if re.search(pat, line):
            return i
    return None


def pdf_pages(path):
    r = subprocess.run(['pdftotext', '-layout', '-enc', 'UTF-8', path, '-'], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                       stderr=subprocess.DEVNULL, timeout=60, creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
    return r.stdout.decode('utf-8', 'replace').split('\f')


def build(figures, pages_of):
    """(facts entries by catalog id, problems). `pages_of(doc)` gives the text of each page, or a problem string."""
    parts, bad, cache = {}, [], {}
    for g in figures['groups']:
        doc = g['doc']
        if doc not in cache:
            cache[doc] = pages_of(doc)
            if isinstance(cache[doc], str):
                bad.append('%s: %s' % (doc, cache[doc]))
        pages = cache[doc]
        if isinstance(pages, str):
            continue
        for pid, p in g['parts'].items():
            if pid in parts:
                bad.append('%s (%s): two groups' % (p['mpn'], pid))
            vals = {}
            for k, (v, unit, page, token) in part_figures(g, p).items():
                line = token_line(pages[page - 1], token) if 0 < page <= len(pages) else None
                if line is None:
                    bad.append('%s %s: "%s" is not on page %d of %s' % (p['mpn'], k, token, page, doc))
                    continue
                vals[k] = {'v': v, 'unit': unit, 'doc': doc, 'page': page, 'line': line}
            if g.get('enable') == 'low':
                # the enable's sense comes from the row that gives its threshold
                src = vals.get('ven') or vals.get('ven_min')
                if src:
                    vals['en_low'] = dict(src, v=1.0, unit='flag')
            parts[pid] = {'mpn': p['mpn'], 'family': g['family'], 'template': g['template'], 'doc': doc,
                          'pages': sorted({x['page'] for x in vals.values()}), 'values': vals, 'missing': part_missing(g, p)}
    return parts, bad


def pages_from(folder, docs):
    def get(doc):
        path = os.path.join(folder, doc)
        if not os.path.isfile(path):
            return 'no PDF, download %s' % docs[doc]['url']
        with open(path, 'rb') as f:
            if hashlib.sha256(f.read()).hexdigest() != docs[doc]['sha256']:
                return 'another revision than the one the figures were read from'
        return pdf_pages(path)
    return get


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument('--pdf', required=True)
    ap.add_argument('--facts', required=True)
    ap.add_argument('--figures', default=FIGURES)
    ap.add_argument('--check', action='store_true')
    a = ap.parse_args(argv)
    with open(a.figures, encoding='utf-8') as f:
        figures = json.load(f)
    parts, bad = build(figures, pages_from(a.pdf, figures['docs']))
    if bad:
        print('%d problems, nothing written' % len(bad))
        for b in bad:
            print('  ' + b)
        return 1
    with open(a.facts, encoding='utf-8') as f:
        facts = json.load(f)
    new = [i for i in parts if i not in facts['parts']]
    changed = [i for i in parts if i in facts['parts'] and facts['parts'][i] != parts[i]]
    print('%d parts, %d figures: %d new, %d changed' % (len(parts), sum(len(p['values']) for p in parts.values()), len(new), len(changed)))
    if a.check:
        return 1 if new or changed else 0
    facts['parts'].update(parts)
    facts['count'] = len(facts['parts'])
    with open(a.facts, 'w', encoding='utf-8', newline='\n') as f:
        json.dump(facts, f, ensure_ascii=False, indent=1)
        f.write('\n')
    return 0


if __name__ == '__main__':
    sys.exit(main())
