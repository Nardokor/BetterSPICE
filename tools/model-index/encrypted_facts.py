#!/usr/bin/env python3
"""Datasheet facts for the encrypted-model live stand-ins.

Reads an accepted fitted plan (a JSON list: one row per encrypted catalog entry that has a real
datasheet, is not a suspect document and is not a model-internal sub-block) and the read-only datasheet text
(<md>/<doc>.md), extracts the key figures of each family by rule and writes one facts file keyed by catalog id.

Numbers only: every value is a number with its unit, its document (relative path in the md corpus), a page and the
line in the md file. Lines are 1-based editor line numbers (the same convention as an editor's gutter or `sed -n`),
so the line of a value is the line a reader jumps to. No datasheet sentence is copied into the
repository; the `missing` list holds our own template key names for figures the md text does not give (never guessed).
A flag stored as 0 because the md gives no such row or sentence (for example an output-discharge flag) cites the first
line of the md's electrical-characteristics section, the table that was searched for it; a flag the md supports cites
the row or sentence that says so.

Usage:
  python tools/model-index/encrypted_facts.py --plan <fitted-plan.json> --md <dir>/datasheets/md \
      --out crates/bs-models/src/equiv_multi/encrypted_facts.json

Rules are per family: gate driver, two-terminal diode/TVS/Schottky, voltage reference, power MOSFET, tri-state
buffer. A part whose pins do not map onto the engine block gets no record in the Rust family (it stays encrypted).
"""
import argparse, bisect, json, os, re, sys
from collections import Counter

# ---------------------------------------------------------------- page derivation
def page_map(lines, header_pages):
    """Boundaries of the pages in a markdown datasheet.

    The md files carry no page markers; each page repeats a running header/footer, and the md header lists the PDF
    pages it holds (`pages [1, 2, ...]`). Find the non-table line that repeats once per page (or one fewer), decide
    from its first position whether the first repeat starts page 1 (TI) or page 2 (ON Semi), and map a line to the
    page in the header's list. Returns (first_is_page1, boundaries, pages) or None.
    """
    n = len(header_pages)
    if n <= 1:
        return (True, [], header_pages)
    cnt = Counter()
    pos = {}
    for i, l in enumerate(lines[1:], 1):
        s = re.sub(r'\s+', ' ', l.strip())
        if len(s) < 8 or len(s) > 160 or s.startswith('|') or s.startswith('---') or s.isdigit():
            continue
        cnt[s] += 1
        pos.setdefault(s, []).append(i)
    cands = []
    for s, k in cnt.items():
        if k in (n, n - 1) and k >= 2:
            ps = pos[s]
            spread = (ps[-1] - ps[0]) / max(1, len(lines))
            if spread > 0.4:
                cands.append((k, spread, ps))
    if not cands:
        return None
    cands.sort(key=lambda c: (-c[0], -c[1], c[2][0]))
    k, spread, ps = cands[0]
    spacing = ps[1] - ps[0] if len(ps) > 1 else len(lines)
    first_is_page1 = (k == n) and (ps[0] < 0.5 * spacing)
    return (first_is_page1, ps, header_pages)

def page_of(pm, line):
    if pm is None:
        return None
    first_is_page1, bounds, pages = pm
    if not pages:
        return None
    if not bounds:
        return pages[0]
    k = bisect.bisect_right(bounds, line)
    idx = k - 1 if first_is_page1 else k
    idx = max(0, min(idx, len(pages) - 1))
    return pages[idx]

# ---------------------------------------------------------------- cell / table helpers
def cells(line):
    # keep empty cells so header and data columns line up ("|a|b|" and "||a|b|" differ by one leading cell)
    s = line.strip()
    if s.startswith('|'):
        s = s[1:]
    if s.endswith('|'):
        s = s[:-1]
    return [c.strip() for c in s.split('|')]

def plain(x):
    return re.sub(r'\s+', ' ', re.sub(r'<[^>]+>', ' ', x or '')).strip()

def cell_nums(x):
    if x is None:
        return []
    return [float(v) for v in re.findall(r'(?<![\w.])[-+]?\d+(?:\.\d+)?', x.replace(',', ''))]

def table_scan(lines):
    """Rows after the last PARAMETER/MIN/TYP/MAX header: (line_no, cells, header) where header = (i_min, i_typ,
    i_max, merged_min_typ, ncol)."""
    hdr = None
    out = []
    for i, l in enumerate(lines):
        s = l.strip()
        if not s.startswith('|'):
            continue
        if re.match(r'^\|[\s:|-]+\|?$', s):
            continue
        c = cells(s)
        joined = plain(' '.join(c))
        if re.search(r'\bMIN\b', joined, re.I) and re.search(r'\bMAX\b', joined, re.I):
            i_min = i_typ = i_max = None
            merged = False
            for k, cc in enumerate(c):
                u = plain(cc).upper()
                if 'MIN' in u and 'TYP' in u:
                    i_min = i_typ = k; merged = True
                elif 'MIN' in u and i_min is None:
                    i_min = k
                elif ('TYP' in u or 'NOM' in u) and i_typ is None:
                    i_typ = k
                elif 'MAX' in u and i_max is None:
                    i_max = k
            if i_typ is not None or i_min is not None:
                hdr = (i_min, i_typ, i_max, merged, len(c))
            continue
        if hdr is None:
            continue
        out.append((i, c, hdr))
    return out

def typ_of(row, hdr):
    i, c, h = row
    i_min, i_typ, i_max, merged, ncol = h
    if hdr is None:
        return None
    if merged:
        if i_typ is not None and i_typ < len(c):
            n = cell_nums(c[i_typ])
            mx = cell_nums(c[i_max]) if i_max is not None and i_max < len(c) else []
            if len(n) == 1 and not mx:
                return n[0]
            if len(n) == 2:
                # a "MIN TYP" column with both numbers: the second is the typical value
                return n[1]
        return None
    if i_typ is not None and i_typ < len(c):
        n = cell_nums(c[i_typ])
        if len(n) == 1:
            return n[0]
    return None

def row_unit(row):
    i, c, h = row
    for x in c:
        u = re.sub(r'[^A-Za-z/]', '', x)
        if u in ('V', 'mV', 'A', 'mA', 'ns', 'us', 'pF', 'mS', 'Ohm', 'mOhm', 'ppm'):
            return u
        if re.search(r'm\s*[?Ω]|mOhm|m\u03a9', x):
            return 'mOhm'
    return None

def find_typ(rows, pat, val_range=None, lookback=3, key=None, skip=None, mpn=None):
    """First table row matching pat whose TYP column (or a continuation row just above it with 25 C) has a value.
    `key` (optional) must appear in the row (a part/family token for tables that list variants). `mpn` (optional)
    ties the row to the part: a row that names other variants only is skipped (multi-part electrical tables)."""
    for k, (i, c, h) in enumerate(rows):
        if not any(re.search(pat, plain(x), re.I) for x in c[:2]):
            continue
        if key and not any(key.lower() in plain(x).lower() for x in c):
            continue
        if mpn is not None and row_variant(mpn, c) is False:
            continue
        if skip and any(re.search(skip, plain(x), re.I) for x in c):
            continue
        v = typ_of((i, c, h), h)
        if v is not None and (val_range is None or val_range[0] <= v <= val_range[1]):
            return v, i
        for j in range(k - 1, max(-1, k - 1 - lookback), -1):
            pi, pc, ph = rows[j]
            if key and not any(key.lower() in plain(x).lower() for x in pc):
                continue
            if mpn is not None and row_variant(mpn, pc) is False:
                continue
            if skip and any(re.search(skip, plain(x), re.I) for x in pc):
                continue
            if any(re.search(r'25\s*(?:\?|°)?\s*C|25\s*C', plain(x), re.I) for x in pc) and not plain(pc[0]):
                v = typ_of((pi, pc, ph), ph)
                if v is not None and (val_range is None or val_range[0] <= v <= val_range[1]):
                    return v, pi
    return None

def feat(lines, pat, lo=None, hi=None):
    for i, l in enumerate(lines):
        m = re.search(pat, l, re.I)
        if m:
            v = float(m.group(1))
            if lo is None or lo <= v <= hi:
                return v, i
    return None

def val_before_unit(c, units):
    """The numeric cell just before a unit cell ('mS', 'pF', 'V', ...) in a row's cell list."""
    for k, x in enumerate(c):
        u = plain(x)
        if u in units:
            for j in range(k - 1, -1, -1):
                m = re.match(r'^([-+]?\d+(?:\.\d+)?)$', plain(c[j]))
                if m:
                    return float(m.group(1))
    return None

# ---------------------------------------------------------------- multi-part tables
# A datasheet that covers several parts (LM5100A/B/C and LM5101A/B/C on one electrical table, LM5134A and LM5134B
# rows, LM5114A/B, ...) lists the variants in the row. A value is tied to the part's own row: the row names this
# part's family and suffix letter (or an abbreviated list such as "A/B/C" that contains it), or the row names no
# part at all (a single-part table or a continuation row). Rows that name only other variants are skipped.
def row_variant(mpn, c):
    """True: the row names this part; False: the row names other variants only; None: the row names no part."""
    m = re.match(r'([A-Z]{2,3}\d{3,5})([A-Z])?', mpn.upper())
    if not m:
        return None
    fam, letter = m.group(1), (m.group(2) or '')
    row = ' '.join(plain(x) for x in c)
    toks = re.findall(r'([A-Z]{2,3}\d{3,5})([A-Z](?:\s*/\s*[A-Z])*)', row)
    if not toks:
        return None
    for f, ls in toks:
        letters = re.findall(r'[A-Z]', ls)
        if f == fam and letter in letters:
            return True
    return False


def minmax_kind(row):
    """('typ'|'min'|'max', value) for the first usable column of a row, or (None, None). A merged MIN/TYP cell
    that lists the 25 C typical and the over-temperature limit as two numbers gives the 25 C typical."""
    i, c, h = row
    i_min, i_typ, i_max, merged, ncol = h
    if merged:
        t = typ_25c(row)
        if t is not None:
            return ('typ', t)
        if i_typ is not None and i_typ < len(c):
            n = cell_nums(c[i_typ])
            if len(n) == 1:
                return ('typ', n[0])
            if len(n) == 2:
                return ('typ', n[1])
        if i_max is not None and i_max < len(c):
            n = cell_nums(c[i_max])
            if len(n) == 1:
                return ('max', n[0])
        if i_min is not None and i_min < len(c):
            n = cell_nums(c[i_min])
            if len(n) == 1:
                return ('min', n[0])
        return (None, None)
    if i_typ is not None and i_typ < len(c):
        n = cell_nums(c[i_typ])
        if len(n) == 1:
            return ('typ', n[0])
    if i_max is not None and i_max < len(c):
        n = cell_nums(c[i_max])
        if len(n) == 1:
            return ('max', n[0])
    if i_min is not None and i_min < len(c):
        n = cell_nums(c[i_min])
        if len(n) == 1:
            return ('min', n[0])
    return (None, None)


def typ_25c(row):
    """A merged MIN/TYP cell that holds the 25 C typical first and the over-temperature limit second
    ("5.4<br>4.5" with conditions "TJ = 25C<br>TJ = -40C to 125C"): returns the 25 C typical."""
    i, c, h = row
    if not h[3] or h[1] is None or h[1] >= len(c):
        return None
    n = cell_nums(c[h[1]])
    cond = ' '.join(plain(x) for x in c)
    if len(n) == 2 and re.search(r'25\s*°?\s*C', cond) and re.search(r'40|125', cond):
        return n[0]
    return None


def section_line(lines, pat=r'(?i)electrical\s+characteristics'):
    """The md line index of the electrical-characteristics section heading (where a part's capability rows are
    listed); used as the search provenance of a flag the md does not support. Table-of-contents entries (dot leaders
    or table rows) and prose mentions are skipped; a heading line is preferred. 0 when the md has no such heading."""
    cands = []
    for i, l in enumerate(lines):
        if not re.search(pat, l):
            continue
        s = l.strip()
        if s.startswith('|') or re.search(r'\.{4,}', s):
            continue
        cands.append(i)
    if not cands:
        return 0
    for i in cands:
        s = lines[i].strip()
        if s.startswith('#') or re.match(r'^\*\*[^*]+\*\*', s):
            return i
    return cands[0]

# ---------------------------------------------------------------- family: gate driver
GD_KEYS = ['vdd_uvlo', 'vdd_hys', 'vb_uvlo', 'src_a', 'snk_a', 'tpd', 'deadtime', 'vth', 'vhys']

def gate_driver(lines, mpn, pins=()):
    rows = table_scan(lines)
    v = {}
    by_line = {i: (i, c, h) for (i, c, h) in rows}

    def put(k, r, unit):
        if r is not None:
            v[k] = {'v': r[0], 'unit': unit, 'line': r[1]}

    def put_mv(k, r):
        put(k, r, 'V')

    # ---- drive currents (source / sink)
    src = snk = None
    # 1. Device Comparison Table with ION PEAK / IOFF PEAK rows (UCC2753x): the part's column
    for i, l in enumerate(lines):
        c = cells(l) if l.strip().startswith('|') else []
        if not c:
            continue
        j = plain(' '.join(c))
        if re.search(r'\bION\s+PEAK\b', j, re.I) or re.search(r'\bIOFF\s+PEAK\b', j, re.I):
            col = None
            for k in range(i - 1, max(-1, i - 5), -1):
                hc = cells(lines[k]) if lines[k].strip().startswith('|') else []
                for kk, x in enumerate(hc):
                    if re.sub(r'[^A-Z0-9]', '', plain(x).upper()) == re.sub(r'[^A-Z0-9]', '', mpn.upper()):
                        col = kk
                if col is not None:
                    break
            if col is not None and col < len(c):
                m = re.search(r'(\d+(?:\.\d+)?)', c[col])
                if m:
                    if re.search(r'ION', c[0], re.I) and src is None:
                        src = (float(m.group(1)), i)
                    if re.search(r'IOFF', c[0], re.I) and snk is None:
                        snk = (float(m.group(1)), i)
    # 2. paired feature sentences
    if src is None or snk is None:
        for i, l in enumerate(lines):
            s = l.replace('â€“', '-').replace('â€”', '-')
            pats = [
                (r'(\d+(?:\.\d+)?)\s*-?\s*A\s+Peak[- ]Source\s+and\s+(\d+(?:\.\d+)?)\s*-?\s*A\s+Peak[- ]Sink', 'src_snk'),
                (r'Peak\s+output\s+current\s+(\d+(?:\.\d+)?)\s*-?\s*A\s+sink,\s*(\d+(?:\.\d+)?)\s*-?\s*A\s+source', 'snk_src'),
                (r'(\d+(?:\.\d+)?)\s*-?\s*A\s+Sink\s+and\s+(\d+(?:\.\d+)?)\s*-?\s*A\s+Source\s+Current', 'snk_src'),
                (r'(\d+(?:\.\d+)?)\s*-?\s*A\s+Peak\s+Output\s+Current\s*\((\d+(?:\.\d+)?)\s*-?\s*A\s+Sink\s+and\s+(\d+(?:\.\d+)?)\s*-?\s*A\s+Source\)', 'snk_src3'),
                (r'(\d+(?:\.\d+)?)\s*-?\s*A\s+and\s+(\d+(?:\.\d+)?)\s*-?\s*A\s+Peak\s+Sink\s+and\s+Source', 'snk_src'),
                (r'(\d+(?:\.\d+)?)\s*-?\s*A\s+source\s+and\s+(\d+(?:\.\d+)?)\s*-?\s*A\s+or\s+(\d+(?:\.\d+)?)\s*-?\s*A\s+sink', 'src_snk_or'),
            ]
            for pat, kind in pats:
                m = re.search(pat, s, re.I)
                if not m:
                    continue
                if kind == 'src_snk':
                    src = src or (float(m.group(1)), i); snk = snk or (float(m.group(2)), i)
                elif kind == 'snk_src':
                    snk = snk or (float(m.group(1)), i); src = src or (float(m.group(2)), i)
                elif kind == 'snk_src3':
                    snk = snk or (float(m.group(2)), i); src = src or (float(m.group(3)), i)
                elif kind == 'src_snk_or':
                    src = src or (float(m.group(1)), i); snk = snk or (float(m.group(3)), i)
                break
            if src is not None and snk is not None:
                break
    # 3. peak source / sink rows; rows that name part variants must name this part
    def peak_row(pats):
        for pat in pats:
            tagged = [row for row in rows if any(re.search(pat, plain(x), re.I) for x in row[1][:2])]
            if not tagged:
                continue
            variants = any(re.search(r'LM51\d\d|UCC27|TPS51', plain(' '.join(row[1]))) for row in tagged)
            r = find_typ(rows, pat, (0.05, 100.0), key=mpn.upper()) if variants else find_typ(rows, pat, (0.05, 100.0))
            if r is not None:
                return r
        return None
    if src is None:
        src = peak_row([r'Peak\s+Source\s+Current', r'Peak\s+pullup\s+current', r'Source/sink\s+peak\s+current', r'Source\s+peak\s+current'])
    if snk is None:
        snk = peak_row([r'Peak\s+Sink\s+Current', r'Peak\s+pulldown\s+current', r'Source/sink\s+peak\s+current', r'sink\s+peak\s+current'])
    # 4. Device Information table row for this part: |LM5100B|CMOS|2 A| -> peak output current, symmetric
    if src is None or snk is None:
        for i, l in enumerate(lines):
            if not l.strip().startswith('|'):
                continue
            c = cells(l)
            if c and re.sub(r'[^A-Z0-9]', '', plain(c[0]).upper()) == re.sub(r'[^A-Z0-9]', '', mpn.upper()):
                for cc in c[1:]:
                    m = re.search(r'^(\d+(?:\.\d+)?)\s*A$', plain(cc))
                    if m:
                        val = float(m.group(1))
                        if src is None: src = (val, i)
                        if snk is None: snk = (val, i)
                        break
    put('src_a', src, 'A'); put('snk_a', snk, 'A')

    # ---- propagation delay: feature sentence first, then table (skip PILOT rows)
    r = None
    for i, l in enumerate(lines):
        s = l.replace('â€“', '-').replace('â€”', '-')
        if re.search(r'propagation', s, re.I):
            m = re.search(r'(\d+(?:\.\d+)?)\s*-?\s*ns\s+(?:Typical|typical)', s)
            if m:
                r = (float(m.group(1)), i); break
    if r is None:
        r = find_typ(rows, r'(?i)\bt\s*pd\b|tPDLH|tPDHL|Propagation\s+Delay|propagation\s+delay|Turn.?on\s+propagation', (1.0, 2000.0), skip=r'PILOT|ppg')
    if r is None:
        # "OUT turnon propagation" row at 25 C whose parameter cell is OCR-garbled ("roaation", "ppg delay"): the unit
        # is in a neighbouring row of the same block. PILOT rows are a different output and stay skipped.
        for k, (i, c, h) in enumerate(rows):
            j = plain(' '.join(c))
            if re.search(r'(?i)PILOT', j) or not re.search(r'(?i)turn.?on', j) or not re.search(r'(?i)propagat|roa|delay', j):
                continue
            if not re.search(r'(?i)25\s*°?\s*C', j):
                continue
            kk, tt = minmax_kind((i, c, h))
            if kk != 'typ' or tt is None or not (1.0 <= tt <= 2000.0):
                continue
            near = [plain(x).lower() for (ni, nc, nh) in rows if i <= ni <= i + 3 for x in nc]
            if 'ns' in near:
                r = (tt, i)
                break
    if r is None:
        r = feat(lines, r'(\d+(?:\.\d+)?)\s*-?\s*ns\s+(?:Typical|typical)', 1.0, 2000.0)
    put('tpd', r, 'ns')

    # ---- dead time
    r = feat(lines, r'(?i)(\d+(?:\.\d+)?)\s*-?\s*ns\s+deadtime', 2.0, 2000.0)
    if r is None:
        r = find_typ(rows, r'(?i)^\s*DT\s*$|deadtime|dead\s+time', (2.0, 2000.0))
    put('deadtime', r, 'ns')

    # ---- UVLO VDD turn-on / rising threshold (VCC(ON) / VCC turn-on threshold rows of the UCD7138 class)
    r = find_typ(rows, r'(?i)VDD\s*rising\s*threshold|VDD\s+UVLO|Turn-on\s+threshold\s+voltage\s+of\s+VDD|Supply\s+start\s+threshold|VCC\s+Under\s+Voltage\s+Lockout\s+\(rising\)|Undervoltage\s+lockout\s+\(rising\)|VDD\s+undervoltage\s+lockout|VCC\s+Under\s+Voltage|^\s*UVLO\b|VCC\s*\(\s*ON\s*\)|VCC\s+turn.?on\s+threshold', (1.0, 30.0), mpn=mpn)
    if r is None:
        r = feat(lines, r'(?i)(\d+(?:\.\d+)?)\s*-?\s*V\s+UVLO', 1.0, 30.0)
    put('vdd_uvlo', r, 'V')
    # ---- VDD turn-off threshold (VCC(OFF) / VCC turn-off threshold rows): the block's turn-off is uvlo - hysteresis
    r = find_typ(rows, r'(?i)VCC\s*\(\s*OFF\s*\)|VCC\s+turn.?off\s+threshold|VVDD\s+OFF|VDD\s+turn.?off\s+threshold|Turn-off\s+threshold\s+voltage\s+of\s+VDD', (1.0, 30.0), mpn=mpn)
    put('vdd_off', r, 'V')
    # ---- VDD hysteresis (mV rows -> V)
    r = find_typ(rows, r'(?i)^\s*VDD[_-]?H\b|^\s*VCCH\b|(VDD|VCC).*hysteresis|hysteresis.*(VDD|VCC)|\bVDD\s+threshold\s+hysteresis|VCC\s*\(\s*hys\s*\)|UVLO\s+hysteresis', (0.01, 5.0), mpn=mpn)
    if r is None:
        rr = find_typ(rows, r'(?i)(VDD|VCC).*hysteresis|hysteresis.*(VDD|VCC)|^\s*VDD[_-]?H\b|^\s*VCCH\b|VCC\s*\(\s*hys\s*\)|UVLO\s+hysteresis', (20.0, 5000.0), mpn=mpn)
        if rr is not None: r = (rr[0] / 1000.0, rr[1])
    put('vdd_hys', r, 'V')
    # ---- bootstrap UVLO (HB-VS) turn-on threshold
    r = find_typ(rows, r'(?i)(HB|VHB).*(rising|turn.?on)|Turn-on\s+threshold\s+voltage\s+of\s+VHB', (1.0, 30.0), mpn=mpn)
    put('vb_uvlo', r, 'V')
    # ---- input high threshold / rising edge
    # a multi-part table (LM5100A/B/C and LM5101A/B/C on one table) lists the family rows: tie the value to this
    # part's row and take the 25 C typical when the MIN/TYP cell holds the 25 C typical first and the over-temperature
    # limit second
    r = None
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if not re.search(r'(?i)Input\s+voltage\s+threshold|High\s+level\s+input\s+voltage\s+threshold|Input\s+signal\s+high\s+threshold|Input\s+Pin.*high\s+threshold', j):
            continue
        if row_variant(mpn, c) is False:
            continue
        t = typ_25c((i, c, h))
        if t is not None and 0.2 <= t <= 12.0:
            r = (t, i)
            break
    if r is None:
        r = find_typ(rows, r'(?i)Input\s+signal\s+high\s+threshold|Input\s+Pin.*high\s+threshold|Logic\s+High|VthH|High\s+level\s+input\s+voltage\s+threshold|Input\s+voltage\s+threshold.*Rising|Input\s+Pin.*threshold|High\s+level\s+input\s+voltage', (0.2, 12.0), mpn=mpn)
    put('vth', r, 'V')
    # ---- input hysteresis (mV rows -> V)
    # a multi-part hysteresis row names the family variants (LM5100A/B/C 500 mV vs LM5101A/B/C 50 mV, LM5134A 0.9 V vs
    # LM5134B 0.68 V): use this part's row; for the LM5134A row the value is on the continuation line above the
    # LM5134B row, which names this part in the variant column
    r = None
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if not re.search(r'(?i)hysteresis', j):
            continue
        rv = row_variant(mpn, c)
        if rv is True:
            kk, tt = minmax_kind((i, c, h))
            if kk == 'typ' and tt is not None and 0.01 <= tt <= 5.0:
                r = (tt, i)
                break
        if rv is False and (i - 1) in by_line:
            pi, pc, ph = by_line[i - 1]
            if not plain(pc[0]) and not plain(pc[1]) and row_variant(mpn, pc) is True:
                kk, tt = minmax_kind((pi, pc, ph))
                if kk == 'typ' and tt is not None and 0.01 <= tt <= 5.0:
                    r = (tt, pi)
                    break
    if r is None:
        r = find_typ(rows, r'(?i)Input\s+(signal\s+|pin\s*\(?HI,?\s*LI\)?\s*)?(threshold\s*)?hysteresis|Input\s+Hysteresis|VIN[_\s]*HYS|VIHYS|^\s*HYS\b', (0.01, 5.0), mpn=mpn)
    if r is None:
        rr = find_typ(rows, r'(?i)Input\s+(signal\s+|pin\s*\(?HI,?\s*LI\)?\s*)?(threshold\s*)?hysteresis|Input\s+Hysteresis|VIN[_\s]*HYS|VIHYS|^\s*HYS\b', (20.0, 5000.0), mpn=mpn)
        if rr is not None: r = (rr[0] / 1000.0, rr[1])
    put('vhys', r, 'V')

    half = any(re.match(r'(?i)HB|HO|HS', str(p)) for p in pins) if pins else False
    keys = [k for k in GD_KEYS if not (k in ('vb_uvlo', 'deadtime') and not half)]
    return v, [k for k in keys if k not in v]

# ---------------------------------------------------------------- family: two-terminal diode / TVS / Schottky
def _cmp_row(lines, mpn):
    """The device comparison table row for this part (numeric Vrwm / Vclamp / Ipp columns)."""
    names = [mpn]
    for suf in ('_TRANS', '_1', '_A'):
        if mpn.endswith(suf):
            names.append(mpn[:-len(suf)])
    nset = {re.sub(r'[^A-Z0-9]', '', n.upper()) for n in names}
    fallback = None
    for i, l in enumerate(lines):
        if not l.strip().startswith('|'):
            continue
        c = cells(l)
        if c and re.sub(r'[^A-Z0-9]', '', plain(c[0]).upper()) in nset:
            nums = [x for x in c[1:] if re.match(r'^[-+]?\d+(?:\.\d+)?\s*(V|A|nA|uA|mA)?$', plain(x))]
            if len(nums) >= 3:
                return i, c
            if fallback is None:
                fallback = (i, c)
    return fallback

def two_terminal(lines, mpn, pins=()):
    v = {}
    rows = table_scan(lines)

    def put(k, val, unit, ln):
        if val is not None:
            v[k] = {'v': val, 'unit': unit, 'line': ln}

    u = mpn.upper()
    is_tvs = ('TVS' in u) or ('TPD' in u)
    if is_tvs:
        # comparison table: Vrwm, Vclamp, Ipp, leakage, package, polarity
        cr = _cmp_row(lines, mpn)
        if cr is not None:
            i, c = cr
            vals = []
            for x in c[1:]:
                m = re.match(r'^([-+]?\d+(?:\.\d+)?)\s*(V|A|nA|uA|mA)?$', plain(x))
                if m:
                    vals.append((float(m.group(1)), m.group(2)))
            if len(vals) >= 3:
                put('vrwm', vals[0][0], 'V', i)
                put('vclamp', vals[1][0], 'V', i)
                put('ipp', vals[2][0], 'A', i)
            if len(vals) >= 4:
                put('leak_nA', vals[3][0], 'nA', i)
            for val, unit in vals:
                if unit == 'nA':
                    put('leak_nA', val, 'nA', i)
            # polarity: the comparison row names it
            j = plain(' '.join(c))
            if re.search(r'Bidirectional', j, re.I):
                put('bidirectional', 1.0, 'flag', i)
            elif re.search(r'Unidirectional', j, re.I):
                put('bidirectional', 0.0, 'flag', i)
        # breakdown voltage: VBR / VBRF row (typ)
        r = find_typ(rows, r'(?i)^\s*V\s*BRF?\b|Break.?down\s+voltage', (1.0, 200.0))
        if r is not None:
            put('vbr', r[0], 'V', r[1])
        # clamp voltage row: VCLAMP / Clamp Voltage (typ), not the forward clamp (VFCLAMP) row; plus its surge current
        rr = find_typ(rows, r'(?i)^\s*V\s*CLAMP\b|Clamp(ing)?\s+voltage', (1.0, 500.0), skip=r'Forward|VFCLAMP')
        if rr is None:
            rr = find_typ(rows, r'(?i)Clamp(ing)?\s+voltage', (1.0, 500.0), skip=r'Forward|VFCLAMP')
        if rr is not None:
            # the comparison table's Vclamp at Ipp is the coherent pair; the electrical row fills in only when absent
            if 'vclamp' not in v:
                put('vclamp', rr[0], 'V', rr[1])
            if 'ipp' not in v:
                c = cells(lines[rr[1]]) if lines[rr[1]].strip().startswith('|') else []
                cond = ' '.join(c[1:5])
                m = re.search(r'(\d+(?:\.\d+)?)\s*A\b', cond)
                if m:
                    put('ipp', float(m.group(1)), 'A', rr[1])
        # TPD feature: "Low ESD Clamping Voltage: 15 V at 16 A TLP"
        m = re.search(r'(\d+(?:\.\d+)?)\s*V\s+at\s+(\d+(?:\.\d+)?)\s*A\s+TLP', '\n'.join(lines), re.I)
        if m:
            ln = next(i for i, l in enumerate(lines) if re.search(r'\d+(?:\.\d+)?\s*V\s+at\s+\d+(?:\.\d+)?\s*A\s+TLP', l, re.I))
            if 'vclamp' not in v: put('vclamp', float(m.group(1)), 'V', ln)
            if 'ipp' not in v: put('ipp', float(m.group(2)), 'A', ln)
        # capacitance: feature text or CIN / CLLine row
        r = feat(lines, r'(?i)(?:Low\s+)?Capacitance:\s*(\d+(?:\.\d+)?)\s*pF', 0.01, 10000.0)
        if r is None:
            r = find_typ(rows, r'(?i)^\s*C\s*IN\b|Input\s+pin\s+capacitance|CLLine|Line\s+capacitance', (0.01, 10000.0))
        if r is not None:
            put('cj', r[0], 'pF', r[1])
        m = re.search(r'(\d+(?:\.\d+)?)\s*to\s*(\d+(?:\.\d+)?)\s*pF\s*\(Typical\)', '\n'.join(lines), re.I)
        if m and 'cj' not in v:
            ln = next(i for i, l in enumerate(lines) if re.search(r'to\s+\d+(?:\.\d+)?\s*pF\s*\(Typical\)', l, re.I))
            put('cj', (float(m.group(1)) + float(m.group(2))) / 2.0, 'pF', ln)
        # reverse stand-off (TPD row VRWM): typ, else the max (the two limits are -x / +x)
        if 'vrwm' not in v:
            for (i, c, h) in rows:
                if not any(re.search(r'(?i)^\s*V\s*RWM\b|Reverse\s+stand.?off\s+voltage', plain(x)) for x in c[:2]):
                    continue
                t = typ_of((i, c, h), h)
                if t is None:
                    i_min, i_typ, i_max, merged, ncol = h
                    mx = cell_nums(c[i_max]) if i_max is not None and i_max < len(c) else []
                    mn = cell_nums(c[i_min]) if i_min is not None and i_min < len(c) else []
                    cand = [abs(x) for x in (mx + mn) if x != 0]
                    t = max(cand) if cand else None
                if t is not None:
                    put('vrwm', abs(t), 'V', i)
                break
        # polarity: the comparison row names it; TPD says "bidirectional" in its title/features
        if 'bidirectional' not in v:
            for i, l in enumerate(lines):
                if re.search(r'Bidirectional', l, re.I):
                    put('bidirectional', 1.0, 'flag', i); break
        if 'bidirectional' not in v:
            put('bidirectional', 0.0, 'flag', 0)
        miss = [k for k in ('vbr', 'vclamp', 'ipp', 'cj', 'vrwm', 'bidirectional') if k not in v]
        return v, miss

    # Schottky diode: VRRM from the ratings line, VF points from the forward-voltage table
    for i, l in enumerate(lines):
        if not l.strip().startswith('|'):
            continue
        c = cells(l)
        j = plain(' '.join(c))
        if re.search(r'(?i)repetitive\s+peak\s+reverse\s+voltage|^\s*V\s*RRM\b', j):
            for cc in c:
                m = re.match(r'^(\d+(?:\.\d+)?)$', plain(cc))
                if m and float(m.group(1)) >= 5:
                    put('vrr', float(m.group(1)), 'V', i); break
            if 'vrr' in v:
                break
    if 'vrr' not in v:
        m = re.search(r'(?i)VRRM\s*\|?\s*(\d+(?:\.\d+)?)\s*(?:V|\|)', '\n'.join(lines))
        if m:
            ln = next(i for i, l in enumerate(lines) if 'VRRM' in l.upper())
            put('vrr', float(m.group(1)), 'V', ln)
    # VF points: rows "|IF= 20 A||V|0.67|0.73|V|" (typ, max) at 25 C and 125 C; keep the 25 C group
    pts = []
    for i, l in enumerate(lines):
        if not l.strip().startswith('|'):
            continue
        c = cells(l)
        j = plain(' '.join(c))
        m = re.search(r'IF\s*=\s*(\d+(?:\.\d+)?)\s*A', j)
        if not m:
            continue
        nums = [float(x) for x in re.findall(r'(?<![\w.])(\d+(?:\.\d+)?)(?![\w.])', j)]
        vs = [x for x in nums if 0.15 <= x <= 2.5 and abs(x - float(m.group(1))) > 1e-9]
        if vs:
            pts.append((float(m.group(1)), vs[0], i))
    # the first point per current, in order of appearance (25 C table comes before the 125 C table)
    seen = {}
    for cur, vf, ln in pts:
        if cur not in seen:
            seen[cur] = (vf, ln)
    order = sorted(seen.items())
    if order:
        if len(order) >= 1:
            put('if', order[0][0], 'A', order[0][1][1]); put('vf', order[0][1][0], 'V', order[0][1][1])
        if len(order) >= 2:
            put('if2', order[-1][0], 'A', order[-1][1][1]); put('vf2', order[-1][1][0], 'V', order[-1][1][1])
        if len(order) >= 3:
            put('if3', order[1][0], 'A', order[1][1][1]); put('vf3', order[1][1][0], 'V', order[1][1][1])
    r = find_typ(rows, r'(?i)Junction\s+Capacitance|^\s*C\s*J\b', (0.01, 10000.0))
    if r is not None:
        put('cj', r[0], 'pF', r[1])
    miss = [k for k in ('vrr', 'vf', 'if', 'cj') if k not in v]
    return v, miss

# ---------------------------------------------------------------- family: voltage reference
def _tight(s):
    return re.sub(r'[^A-Z0-9]', '', (s or '').upper())


def _names_part(mpn, c):
    """True when a row's cells name this part (a whole token, so REF6045 does not match REF60450)."""
    tok = re.escape(mpn.upper())
    return any(re.search(r'(?<![A-Z0-9])' + tok + r'(?![A-Z0-9])', plain(x).upper()) for x in c)


def _variant_group(rows, k):
    """Row k and the rows of its variant group: a variant cell that ends with a comma continues into the next row."""
    out = [k]
    j = k
    while j + 1 < len(rows):
        cells_j = rows[j][1]
        if any(plain(x).rstrip().endswith(',') for x in cells_j[:3] if plain(x)):
            out.append(j + 1)
            j += 1
        else:
            break
    j = k
    while j - 1 >= 0:
        cells_p = rows[j - 1][1]
        if any(plain(x).rstrip().endswith(',') for x in cells_p[:3] if plain(x)):
            out.append(j - 1)
            j -= 1
        else:
            break
    return sorted(out)


def _typed(row, hdr):
    """The typical value of a row, also when a merged MIN/TYP column holds the typical alone beside a maximum."""
    i, c, _h = row
    if hdr is None:
        return None
    i_min, i_typ, i_max, merged, ncol = hdr
    if i_typ is None or i_typ >= len(c):
        return None
    n = cell_nums(c[i_typ])
    if merged:
        if len(n) == 2:
            return n[1]                       # MIN TYP: the second number is the typical
        if len(n) == 1:
            return n[0]                       # TYP alone (the MIN cell is empty, or the minimum is not given)
        return None
    return n[0] if len(n) == 1 else None


def reference(lines, mpn, pins=()):
    v = {}
    rows = table_scan(lines)

    def put(k, val, unit, ln):
        if val is not None:
            v[k] = {'v': val, 'unit': unit, 'line': ln}

    shunt = any(str(p).upper() in ('CATHODE', 'ANODE', 'K', 'A') for p in pins)
    if shunt:
        # shunt: VZ at IZ = 100 uA, ZZ at 1 mA
        r = find_typ(rows, r'(?i)^\s*V\s*Z\b|Reverse\s+breakdown\s+voltage', (0.5, 20.0))
        put('vref', r[0] if r else None, 'V', r[1] if r else None)
        r = find_typ(rows, r'(?i)^\s*Z\s*Z\b|Reverse\s+dynamic\s+impedance', (0.001, 100.0))
        put('rout', r[0] if r else None, 'Ohm', r[1] if r else None)
        return v, [k for k in ('vref', 'rout') if k not in v]

    # series reference: VOUT is the row where the part name is the label and the row has one numeric cell
    # (the OUTPUT VOLTAGE table: ||REF6045||4.5|||). Other tables name the part in a condition column and carry
    # two numbers (min/max of VIN, IL); those are rejected by the single-number rule.
    row_hit = None
    for i, l in enumerate(lines):
        if not l.strip().startswith('|'):
            continue
        c = cells(l)
        first_nonempty = next((plain(x) for x in c if plain(x)), '')
        if re.sub(r'[^A-Z0-9]', '', first_nonempty.upper()) != re.sub(r'[^A-Z0-9]', '', mpn.upper()):
            continue
        k = next((j for j, x in enumerate(c) if re.sub(r'[^A-Z0-9]', '', plain(x).upper()) == re.sub(r'[^A-Z0-9]', '', mpn.upper())), None)
        rest = [plain(x) for x in c[(k + 1 if k is not None else 0):] if plain(x)]
        if len(rest) == 1:
            m = re.match(r'^(\d+(?:\.\d+)?)$', rest[0])
            if m and 0.5 <= float(m.group(1)) <= 60.0:
                row_hit = (float(m.group(1)), i)
                break
    if row_hit is not None:
        put('vref', row_hit[0], 'V', row_hit[1])
    # output impedance (mOhm column): row "Output impedance | ... | 50 | m?" -> 0.05 Ohm
    for i, l in enumerate(lines):
        if not l.strip().startswith('|'):
            continue
        c = cells(l)
        j = plain(' '.join(c))
        if re.search(r'(?i)Output\s+impedance', j):
            m = re.search(r'(\d+(?:\.\d+)?)\s*m\s*[?Ω]|mOhm|m\u03a9', j)
            if m:
                put('rout', float(m.group(1)) * 1e-3, 'Ohm', i); break
            r = find_typ(rows, r'(?i)Output\s+impedance', (0.001, 100.0))
            if r is not None:
                put('rout', r[0], 'Ohm', r[1]); break
    # short-circuit current (mA): ISC ... 10.5 mA
    for i, l in enumerate(lines):
        if not l.strip().startswith('|'):
            continue
        c = cells(l)
        j = plain(' '.join(c))
        if re.search(r'(?i)^\s*I\s*SC\b|Short.?circuit\s+current', j):
            mm = re.search(r'(\d+(?:\.\d+)?)\s*mA', j)
            if mm:
                put('ilim', float(mm.group(1)) * 1e-3, 'A', i); break
    # supply current ICC (mA): a multi-variant table puts the 25 C typical on a row whose variant list continues
    # into the next row ("REF6045," ... "REF6050") and a merged MIN/TYP column can hold the typical alone beside a
    # maximum ("TA= 25 C | 0.83 | 0.95"). REF6045 and REF6050 share the ICC row: 0.83 mA typ at 25 C (md 349-350).
    for k, (i, c, h) in enumerate(rows):
        if not re.search(r'(?i)^\s*I\s*CC\b|Supply\s+current', plain(' '.join(c[:2]))):
            continue
        grp = _variant_group(rows, k)
        if not any(_names_part(mpn, rows[j][1]) for j in grp):
            continue
        tt = _typed((i, c, h), h)
        if tt is not None and 0.05 <= tt <= 50.0:
            put('iq', tt * 1e-3, 'A', i)
            break
    if 'iq' not in v:
        r = find_typ(rows, r'(?i)^\s*I\s*CC\b|Supply\s+current', (0.05, 50.0))
        if r is not None:
            put('iq', r[0] * 1e-3, 'A', r[1])
    # line regulation in ppm/V: the multi-variant table puts the 25 C typical on the row above the label row
    # (REF6045: 4 ppm/V on the REF6030/6033/6041/6045 group row, md 287; REF6050: 7 ppm/V, md 289); the label row
    # itself gives the over-temperature maximum. The block runs from the label row to the next parameter row.
    for k, (i, c, h) in enumerate(rows):
        if not re.search(r'(?i)Line\s+regulation', plain(' '.join(c[:2]))):
            continue
        lo = k
        while lo - 1 >= 0 and not plain(rows[lo - 1][1][0]) and not plain(rows[lo - 1][1][1]):
            lo -= 1
        hi = k
        while hi + 1 < len(rows) and not plain(rows[hi + 1][1][0]) and not plain(rows[hi + 1][1][1]):
            hi += 1
        for j in range(lo, hi + 1):
            if not any(_names_part(mpn, rows[q][1]) for q in _variant_group(rows, j)):
                continue
            tt = _typed(rows[j], rows[j][2])
            if tt is not None and 0.05 <= tt <= 1000.0:
                put('lnr', tt * 1e-6, 'V/V', rows[j][0])
                break
        if 'lnr' in v:
            break
    if 'lnr' not in v:
        r = find_typ(rows, r'(?i)Line\s+regulation', (0.05, 1000.0), key=mpn.upper())
        if r is not None:
            put('lnr', r[0] * 1e-6, 'V/V', r[1])
    miss = [k for k in ('vref', 'rout', 'ilim', 'iq', 'lnr') if k not in v]
    return v, miss

# ---------------------------------------------------------------- family: power MOSFET
def mosfet(lines, mpn, pins=()):
    v = {}
    rows = table_scan(lines)
    byline = {i: (c, h) for (i, c, h) in rows}

    def put(k, val, unit, ln):
        if val is not None:
            v[k] = {'v': val, 'unit': unit, 'line': ln}

    # gate threshold (typ)
    r = find_typ(rows, r'(?i)^\s*V\s*GS\s*\(?\s*th|Gate\s+Threshold\s+Voltage', (0.2, 10.0))
    put('vto', r[0] if r else None, 'V', r[1] if r else None)

    # Rds(on): the RDS(ON) row(s) and their continuation rows with VGS = x V
    last_rds = False
    prev_munit = False
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if re.search(r'(?i)RDS\s*\(?\s*ON|On\s+Resistance', j) or re.search(r'(?i)Static\s+Drain.{0,20}Source', j):
            last_rds = True
        elif plain(c[0]):
            last_rds = False
        if not last_rds:
            continue
        m = re.search(r'VGS\s*=\s*(\d+(?:\.\d+)?)\s*V', j)
        if not m:
            continue
        vgs = float(m.group(1))
        # the typ value: from the TYP column, else the numeric cell after the symbol
        val = typ_of((i, c, h), h)
        if val is None:
            nums = [float(x) for x in re.findall(r'(?<![\w.])(\d+(?:\.\d+)?)(?![\w.])', j) if float(x) != vgs]
            val = nums[0] if nums else None
        if val is None:
            continue
        # unit: mOhm when a cell says m<unit> (m?, mΩ, m� garbled); continuation rows inherit the parent row's unit
        own_m = any(plain(x).lower().startswith('m') and len(plain(x)) <= 3 for x in c) or bool(re.search(r'(?i)mOhm|\bm\s*[?Ω\u03a9]', j))
        if own_m:
            prev_munit = True
            munit = True
        elif plain(c[0]) and not re.search(r'(?i)On\s+Resistance', j):
            prev_munit = False
            munit = False
        else:
            munit = prev_munit
        val = val * 1e-3 if munit else val
        if not (0.0005 <= val <= 100.0):
            continue
        if abs(vgs - 10.0) < 0.01 and 'rds_on' not in v:
            put('rds_on', val, 'Ohm', i); put('rds_vgs', 10.0, 'V', i)
        elif 2.5 <= vgs <= 9.5 and 'rds_on2' not in v:
            put('rds_on2', val, 'Ohm', i); put('rds_vgs2', vgs, 'V', i)

    # forward transconductance gm (mS) and its test current
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if re.search(r'(?i)Transconductance', j) and re.search(r'(?i)\bgm\b', j):
            g = val_before_unit(c, ('mS', 'S'))
            m = re.search(r'ID\s*=\s*(\d+(?:\.\d+)?)\s*(mA|A)', j)
            if g is not None and m:
                unit = m.group(2).lower()
                ida = float(m.group(1)) * (1e-3 if unit == 'ma' else 1.0)
                put('gm', g * (1e-3 if val_before_unit(c, ('mS',)) is not None else 1.0), 'S', i)
                put('gm_id', ida, 'A', i)
                break

    # capacitances Ciss / Crss / Coss (pF)
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        for key, pat in [('ciss', r'Ciss|Input\s+Capacitance'), ('crss', r'Crss|Reverse\s+Transfer'), ('coss', r'Coss|Output\s+Capacitance')]:
            if key in v or not re.search(pat, j, re.I):
                continue
            p = val_before_unit(c, ('pF',))
            if p is not None:
                put(key, p * 1e-12, 'F', i)

    # body diode forward voltage VSD at IS
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if re.search(r'(?i)V\s*SD\b|Source\s+Drain\s+Forward\s+On\s+Voltage|body\s+diode', j):
            m = re.search(r'IS\s*=\s*(\d+(?:\.\d+)?)\s*A', j)
            vs = [float(x) for x in re.findall(r'(?<![\w.])(\d+(?:\.\d+)?)(?![\w.])', j) if 0.2 <= float(x) <= 2.5]
            if vs:
                put('vsd', vs[0], 'V', i)
                if m:
                    put('vsd_i', float(m.group(1)), 'A', i)
                break
    if 'vsd' not in v:
        # an "Inverse Diode" table with its own Symbol / Value / Unit header is not in the MIN/TYP/MAX rows:
        # "Forward Voltage Drop (typ.) at VGS= 0, IF= 0.3 A, Tj= 25 C | VF | 0.85 | V" (2N7002 md 64)
        for i, l in enumerate(lines):
            if not l.strip().startswith('|'):
                continue
            c = cells(l)
            j = plain(' '.join(c))
            if not re.search(r'(?i)Forward\s+Voltage\s+Drop', j) or not re.search(r'(?i)V\s*GS\s*=\s*0|IF\s*=\s*([\d.]+)\s*A', j):
                continue
            vf = val_before_unit(c, ('V',))
            mi = re.search(r'(?i)IF\s*=\s*([\d.]+)\s*A', j)
            if vf is not None and 0.2 <= vf <= 2.5:
                put('vsd', vf, 'V', i)
                if mi:
                    put('vsd_i', float(mi.group(1)), 'A', i)
                break

    # breakdown voltage: typ of the first V(BR)DSS row (25 C), not the TJ = 150 C continuation row
    r = None
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if re.search(r'(?i)V\s*\(?\s*BR\s*\)?\s*DSS|Drain.?to.?Source\s+Breakdown|Breakdown\s+Voltage', j):
            t = typ_of((i, c, h), h)
            if t is None:
                nums = [float(x) for x in re.findall(r'(?<![\w.])(\d+(?:\.\d+)?)(?![\w.])', j) if 5.0 <= float(x) <= 2000.0]
                if len(nums) >= 2:
                    t = nums[1]
                elif nums:
                    t = nums[0]
            if t is not None:
                r = (t, i)
                break
    put('vbr', r[0] if r else None, 'V', r[1] if r else None)

    # pin configuration line ("Pin configuration 1 = Gate, 2 = Source, 3 = Drain"): pin numbers as numbers
    for i, l in enumerate(lines):
        if re.search(r'(?i)pin\s+configuration', l):
            for role in ('Gate', 'Source', 'Drain'):
                mm = re.search(r'(\d)\s*=\s*' + role, l, re.I)
                if mm:
                    put('pin_' + role[0].lower(), float(mm.group(1)), 'pin', i)
            if i >= 0 and any(k.startswith('pin_') for k in v):
                break

    miss = [k for k in ('vto', 'rds_on', 'gm', 'ciss', 'crss', 'coss', 'vsd', 'vbr') if k not in v]
    return v, miss

# ---------------------------------------------------------------- family: tri-state buffer (SN74LVC125A)
def tri_buffer(lines, mpn, pins=()):
    v = {}
    # switching table: row "t | A | Y | 3.3 V | 1 | 2.5 | 4.6 | ...": input A (row with A and Y), 3.3 V, typ 2.5
    tpd = None
    for i, l in enumerate(lines):
        if not l.strip().startswith('|'):
            continue
        c = cells(l)
        if any(plain(x) == 'A' for x in c) and any(plain(x) == 'Y' for x in c):
            for j in range(i + 1, min(i + 9, len(lines))):
                s = lines[j]
                if '3.3 V' in s:
                    m = re.search(r'3\.3\s*V[^|]*\|\s*1\s*\|\s*(\d+(?:\.\d+)?)\s*\|', s)
                    if m:
                        tpd = (float(m.group(1)), j)
                if tpd:
                    break
            if tpd:
                break
    if tpd is not None:
        v['tpd'] = {'v': tpd[0], 'unit': 'ns', 'line': tpd[1]}
    return v, [k for k in ('tpd',) if k not in v]

# ---------------------------------------------------------------- family: load switch / eFuse
def _minmax_cell(row, h):
    i, c, hdr = row
    i_min, i_typ, i_max, merged, ncol = hdr
    out = []
    for k in (i_min, i_max):
        if k is not None and k < len(c):
            out += cell_nums(c[k])
    return out

def _unit_cell(c):
    """A unit token in a row's own cells ('µA' -> 'ua', the OCR replacement char '�A' -> 'ua')."""
    for x in c:
        u = plain(x).lower().replace('µ', 'u').replace('μ', 'u').replace('�', 'u').replace('?', 'u').replace(' ', '')
        if u in ('a', 'ma', 'ua', 'na', 'mv', 'v', 'ms', 'us', 'ns', 's', 'db', 'ohm', 'mohm', 'kohm', 'ω', 'w', 'kw', '%', '%/v', '%/ma'):
            return u
    return None

def _near_unit(rows, k, pats, back=4, fwd=6):
    """A unit token ('mA', 'us', ...) in the row or within a few rows of the same block."""
    for j in range(max(0, k - back), min(len(rows), k + fwd + 1)):
        for x in rows[j][1]:
            u = plain(x).lower().replace('µ', 'u').replace('μ', 'u')
            for p in pats:
                if re.fullmatch(p, u):
                    return u
    return None

def _time_s(v, unit):
    u = (unit or '').lower().replace('µ', 'u').replace('μ', 'u')
    if u in ('ms', 'm'):
        return v * 1e-3
    if u in ('us', 'u', 's'):
        return v * (1e-6 if u == 'u' or u == 'us' else 1.0)
    if u in ('ns', 'n'):
        return v * 1e-9
    return None

def _amp_a(v, unit):
    u = (unit or '').lower().replace('µ', 'u').replace('μ', 'u')
    if u == 'ma':
        return v * 1e-3
    if u in ('ua', 'u'):
        return v * 1e-6
    if u == 'na':
        return v * 1e-9
    if u == 'a':
        return v
    return None

def _loads_a(text):
    """Load currents (A) a test-condition cell states: `IOUT = 150 mA`, `IOUT = 0mA`, `500 uA <= IOUT <= 200 mA`,
    `0 uA < IO < 200 mA`, `Iout = 0.1 mA to 350 mA`. A range gives both bounds (the lower bound is the row's load)."""
    out = []
    t = (text or '').replace('µ', 'u').replace('μ', 'u').replace('\u2013', '-').replace('\u2212', '-')
    for m in re.finditer(r'(?i)(?:IOUT|IO)\s*(?:=|<=|≤|<|to)?\s*([\d.]+)\s*(mA|A|uA|nA)\b', t):
        a = _amp_a(float(m.group(1)), m.group(2).lower())
        if a is not None:
            out.append(a)
    for m in re.finditer(r'(?i)([\d.]+)\s*(mA|A|uA|nA)\s*(?:<=|≤|<)\s*(?:IOUT|IO)\b', t):
        a = _amp_a(float(m.group(1)), m.group(2).lower())
        if a is not None:
            out.append(a)
    return out


def _current_of(text):
    """The current a test condition gives: `IOUT = 200 mA`, `IL = 0.15 A`, or the OCR-glued `I200 mA`."""
    m = re.search(r'(?i)(?:IOUT|IL)\s*=\s*([\d.]+)\s*(m?A)\b', text or '')
    if not m:
        m = re.search(r'(?<![A-Za-z0-9])I\s*(\d+(?:\.\d+)?)\s*(m?A)\b', text or '')
    if not m:
        return None
    return float(m.group(1)) * (1e-3 if m.group(2).lower() == 'ma' else 1.0)


def _ohm(v, unit):
    u = (unit or '').lower().replace('µ', 'u').replace('μ', 'u')
    if u in ('kω', 'kw', 'kohm', 'k'):
        return v * 1e3
    if u in ('ω', 'w', 'ohm'):
        return v
    if u in ('mω', 'mohm', 'mw', 'm'):
        return v * 1e-3
    return None

def loadsw(lines, mpn, pins=()):
    """Load switch / eFuse: Rds(on), current limit vs R_ILIM (k_ilim), rise time, enable threshold, fault timeout,
    input range, quiescent current and output discharge. Numbers only; a figure without a usable value is missing."""
    v = {}
    rows = table_scan(lines)

    def put(k, val, unit, ln):
        if val is not None and ln is not None:
            v[k] = {'v': val, 'unit': unit, 'line': ln}

    up = [str(p).upper() for p in pins]
    is_efuse = any(re.search(r'^ILIM', p) for p in up)

    def rds_label(c):
        return re.search(r'(?i)RDS|R\s*ON\b|on.?state\s+resistance|On\s+Resistance|Static\s+drain|^DS\(on\)', plain(' '.join(c[:2])))

    # ---- Rds(on) / RON: the first RDS(ON) row with a typical value; the block's unit cell decides mOhm vs Ohm
    k0 = next((k for k, (i, c, h) in enumerate(rows) if rds_label(c)), None)
    if k0 is not None:
        munit = False
        for j in range(k0, len(rows)):
            cj = rows[j][1]
            first = plain(cj[0])
            if j > k0 and first and not rds_label(cj) and first not in ('R', 'DS(on)', 'RDS(on)'):
                break
            for x in cj:
                u = plain(x).lower()
                if (u.startswith('m') and len(u) <= 3) or 'mohm' in u or 'mω' in u:
                    munit = True
        for j in range(k0, len(rows)):
            cj = rows[j][1]
            first = plain(cj[0])
            if j > k0 and first and not rds_label(cj) and first not in ('R', 'DS(on)', 'RDS(on)'):
                break
            tt = typ_of((rows[j][0], cj, rows[j][2]), rows[j][2])
            if tt is None:
                continue
            val = tt * 1e-3 if munit else tt
            if 0.0005 <= val <= 100.0:
                put('ron', val, 'Ohm', rows[j][0])
                break

    # ---- input voltage range (pure numeric cells only: a VIN row's conditions carry temperatures and currents)
    for i, l in enumerate(lines):
        if not l.strip().startswith('|'):
            continue
        c = cells(l)
        j = plain(' '.join(c))
        if re.search(r'(?i)Operating input voltage|Operational Power Supply|Operating Supply Voltage|Input voltage, IN\b|Input voltage of IN|VCC Range', j):
            nums = [float(x) for x in (plain(y).strip('*') for y in c) if re.fullmatch(r'\d+(?:\.\d+)?', x)]
            nums = [n for n in nums if 0.3 <= n <= 100.0]
            if len(nums) >= 2:
                put('vin_min', min(nums), 'V', i)
                put('vin_max', max(nums), 'V', i)
                break

    # ---- enable / ON threshold. The turn-on level must be a rising typical; a threshold the md gives only as a
    # minimum (VIH min, VIN_high min), a maximum (SHDN rising max) or a falling typical is stored under a flagged
    # key (ven_min / ven_max / ven_fall) and named as such in `how`, never in a typical slot.
    prefer_shdn = any('SHDN' in p for p in up)
    von = ven_min = ven_max = ven_fall = None
    enable_rows = []

    def en_ok(j):
        return (not prefer_shdn) or ('SHDN' in j.upper())

    # 1. a rising enable / SHDN threshold row (ENR, SHDNR, SHUTR, "Enable threshold ... rising")
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if not en_ok(j):
            continue
        if re.search(r'(?i)(ENR|SHDNR|SHUTR|SHDN threshold|Enable threshold|EN threshold|Input pin rising logic threshold)', j) and re.search(r'(?i)rising', j) and re.search(r'(?i)threshold|ENR|SHUTR', j):
            enable_rows.append((i, c, h))
            kk, tt = minmax_kind((i, c, h))
            if tt is not None and 0.1 <= tt <= 10.0:
                if kk == 'typ':
                    von = (tt, i)
                elif kk == 'max':
                    ven_max = (tt, i)
                else:
                    ven_min = (tt, i)
                break
    # 2. high-level input rows (VIH / VIN_high): most tables give only the minimum; floor it as `ven_min`. Every
    # matching row is collected (a second EC table repeats VIH beside the enable hysteresis row), but the first
    # usable figure wins.
    if von is None and ven_min is None and ven_max is None:
        for (i, c, h) in rows:
            j = plain(' '.join(c))
            if re.search(r'(?i)^\s*VIH\b|High.?level input voltage|Input Voltage\s*[−-]\s*High|Input Voltage\s*−\s*High', j):
                enable_rows.append((i, c, h))
                if von is not None or ven_min is not None or ven_max is not None:
                    continue
                kk, tt = minmax_kind((i, c, h))
                if tt is not None and 0.1 <= tt <= 10.0:
                    if kk == 'min':
                        ven_min = (tt, i)
                    elif kk == 'max':
                        ven_max = (tt, i)
                    else:
                        von = (tt, i)
    # 3. a falling enable threshold: the typical is a falling typical, flagged `ven_fall`; the row's minimum and
    # maximum bounds are flagged `ven_min` / `ven_max` too (a part whose rising row gives only a maximum, such as a
    # SHDN input, gets its falling minimum here). The row must be an enable / SHDN threshold: a supply
    # undervoltage-protection falling threshold (VUVP) is not an enable threshold.
    if von is None and ven_fall is None:
        for (i, c, h) in rows:
            j = plain(' '.join(c))
            if not en_ok(j):
                continue
            if re.search(r'(?i)VUVP|under.?voltage\s+protection|VDD\s+under|VIN\s+under', j):
                continue
            if not re.search(r'(?i)\b(EN|VEN|SHDN|ENABLE)\b', j):
                continue
            if not re.search(r'(?i)(?:EN|SHDN)\s+threshold.*falling|VEN_TRIP\b|Enable threshold.*falling|threshold.*falling', j):
                continue
            kk, tt = minmax_kind((i, c, h))
            if tt is None or not (0.1 <= tt <= 10.0):
                continue
            enable_rows.append((i, c, h))
            if kk == 'typ':
                if ven_fall is None and ven_min is None and ven_max is None:
                    ven_fall = (tt, i)
                    mm = _minmax_cell((i, c, h), h)
                    if mm:
                        if min(mm) >= 0.1:
                            ven_min = (min(mm), i)
                        if max(mm) <= 10.0:
                            ven_max = (max(mm), i)
            elif kk == 'min':
                if ven_min is None:
                    ven_min = (tt, i)
                break
            else:
                if ven_max is None:
                    ven_max = (tt, i)
                break
    # 4. enable / input hysteresis: a hysteresis row next to the enable threshold row (within 4 rows of it, same
    # table block). The block has no hysteresis parameter (it switches at `von`), so the figure is named in `how`
    # as not modelled and carries the switch-template 20 % hysteresis limit in the documented limits.
    ven_hys = ven_hys_min = ven_hys_max = None
    for (ei, ec, eh) in list(enable_rows):
        for k, (i, c, h) in enumerate(rows):
            if not (ei <= i <= ei + 4):
                continue
            j = plain(' '.join(c))
            if not re.search(r'(?i)hysteresis', j):
                continue
            if re.search(r'(?i)UVLO|under.?voltage|thermal|shutdown|low.?IQ|foldback|window', j):
                continue
            kk, tt = minmax_kind((i, c, h))
            if kk != 'typ' or tt is None:
                continue
            u = _near_unit(rows, k, [r'mv', r'v'])
            if u == 'mv':
                tt = tt * 1e-3
            if not (0.005 <= tt <= 3.0):
                continue
            mm = _minmax_cell((i, c, h), h)
            if mm:
                sc = 1e-3 if u == 'mv' else 1.0
                ven_hys_min = (min(mm) * sc, i)
                ven_hys_max = (max(mm) * sc, i)
            ven_hys = (tt, i)
            break
        if ven_hys is not None:
            break
    for k, val in (('von', von), ('ven_min', ven_min), ('ven_max', ven_max), ('ven_fall', ven_fall),
                   ('ven_hys', ven_hys), ('ven_hys_min', ven_hys_min), ('ven_hys_max', ven_hys_max)):
        if val is not None:
            put(k, val[0], 'V', val[1])

    # ---- quiescent / enabled supply current (given in the facts; the engine loadsw block draws no supply current)
    last = ''
    for k, (i, c, h) in enumerate(rows):
        j = plain(' '.join(c))
        if plain(c[0]):
            last = plain(c[0])
        full = (last + ' | ' + j).lower()
        if re.search(r'disabled|off.?state|standby|shutdown|leakage', full):
            continue
        on = re.search(r'enabled|on.?state|en\s*=\s*high|ven\s*=\s*vin|no load', full) and re.search(r'supply current|quiescent|operating current|i\s*in_on|iin|i\s*in\b|i\s*se\b|enabled,?\s+in\b', full)
        if not on:
            continue
        tt = typ_of((i, c, h), h)
        if tt is None:
            continue
        u = _near_unit(rows, k, [r'm?ua?', r'm?a'])
        a = _amp_a(tt, 'uA' if u in ('ua', 'u') else u)
        if a is not None and 1e-6 <= a <= 1.0:
            put('iq', a, 'A', i)
            break

    # ---- output rise / ramp time: a row with a time unit (an external-cap dVdT condition is accepted and reported)
    for k, (i, c, h) in enumerate(rows):
        j = plain(' '.join(c[:2]))
        if not re.search(r'(?i)output\s+rise\s+time|rise\s+time,\s*output|out\s+voltage\s+rise\s+time|output\s+ramp\s+time', j):
            continue
        tt = typ_of((i, c, h), h)
        if tt is None:
            continue
        u = None
        for x in c:
            uu = plain(x).lower().replace('µ', 'u').replace('μ', 'u')
            if uu in ('ms', 'us', 'ns', 's', 'm', 'u', 'n'):
                u = uu
                break
        if u is None:
            continue
        t = _time_s(tt, u)
        if t is not None and 1e-8 <= t <= 10.0:
            put('t_rise', t, 's', i)
            break

    # ---- slew rate (a voltage rate, not a rise time: kept as a figure for the record's note)
    for (i, c, h) in rows:
        j = plain(' '.join(c[:2]))
        if re.search(r'(?i)Slew\s+Rate\s+On|slew\s+rate.*(on|rise)', j):
            tt = typ_of((i, c, h), h)
            if tt is not None and 0.001 <= tt <= 1000.0:
                put('slew_on', tt, 'V/us', i)
                break

    # ---- plain load switch fixed current limit: a row "Current-limit" / "IOS" with a typical current (the plain
    # loadsw block ignores `ilim`, so the record names the figure as not modelled; it is never a synthetic fact)
    if not is_efuse:
        for (i, c, h) in rows:
            j = plain(' '.join(c))
            if re.search(r'(?i)short.?circuit|thermal|foldback', j):
                continue
            if not re.search(r'(?i)current.?limit|^\s*IOS\b|\bIOS\b', j):
                continue
            kk, tt = minmax_kind((i, c, h))
            if kk != 'typ' or tt is None:
                continue
            u = _unit_cell(c) or _near_unit(rows, rows.index((i, c, h)), [r'm?a'])
            a = _amp_a(tt, u) if u else None
            if a is None or not (0.05 <= a <= 20.0):
                continue
            put('ilim', a, 'A', i)
            mm = _minmax_cell((i, c, h), h)
            if mm:
                lo, hi = min(mm), max(mm)
                a_lo = _amp_a(lo, u)
                a_hi = _amp_a(hi, u)
                if a_lo is not None and a_lo >= 0.05:
                    put('ilim_min', a_lo, 'A', i)
                if a_hi is not None and a_hi <= 20.0:
                    put('ilim_max', a_hi, 'A', i)
            break

    # ---- eFuse current limit: rows "R(ILIM) = X" with the current I(OL)/I(LIM); k_ilim = I * R (first row), the
    # next two rows are the residual check. The parameter label of a data row is its own parameter cell, else the
    # nearest label row above it in the same table block, else the nearest label below it (an OCR table can put a
    # group label on a continuation row). A short-circuit current-limit row (IOS / "short-circuit current limit")
    # is a different specification from the current limit and is NOT used as a current-limit residual. A part whose
    # only current-limit rows are the IOS rows (the md gives no separate ILIM row) keeps its first row as the
    # current limit; any part that has IOS rows sets the `ilim_short` flag so the record says those rows are not
    # current-limit residuals.

    def _row_label(k):
        i, c, _h = rows[k]
        lab = [plain(x) for x in c[:2] if plain(x)]
        if lab and not re.search(r'(?i)^\s*(MIN|TYP|MAX|UNIT|NOM)\s*$', lab[0]):
            return ' '.join(lab)
        for (a, b, step) in ((i - 1, -1, -1), (i + 1, min(len(lines), i + 30), 1)):
            j = a
            while j != b:
                l = lines[j].strip()
                if re.match(r'^\|[\s:|-]+\|?$', l):
                    j += step
                    continue
                if not l.startswith('|'):
                    break
                u = plain(' '.join(cells(l)))
                if re.search(r'\bMIN\b', u) and re.search(r'\bMAX\b', u):
                    break
                cj = cells(l)
                lab = [plain(x) for x in cj[:2] if plain(x)]
                if lab and not re.search(r'(?i)^\s*(MIN|TYP|MAX|UNIT|NOM)\s*$', lab[0]):
                    return ' '.join(lab)
                j += step

    def _is_short(label):
        return bool(re.search(r'(?i)\bIOS\b|I\(OS\)|short.?circuit', label))

    def _is_cur(label):
        # a current-limit row: "current limit", "Over Load current limit", "I(LIM)", "I(OL)", "ILIMSEL current limit",
        # the OUT short-circuit current limit (IOS), or the section heading above the first row ("CURRENT LIMIT")
        return bool(re.search(r'(?i)current.?limit|I\(OL\)|I\(LIM\)|ILIMSEL|over.?load|short.?circuit|\bIOS\b|I\(OS\)', label))

    def _ec_rilim_default():
        """The EC table's default current-limit resistor(s) and the pin they select: `RILIM_SET = 22.1 kOhm`,
        `RILIM_HI = 20 kOhm` with `VILIM_SEL = VIN`, or `R(ILIM) = 150 kOhm`."""
        for l in lines:
            t = plain(l).replace('Ω', 'Ohm').replace('ω', 'Ohm')
            if not re.search(r'(?i)Conditions are|Unless otherwise', t):
                continue
            d = {}
            for m in re.finditer(r'(?i)R\s*\(?\s*ILIM(?:_(SET|HI|LO))?\s*\)?\s*=\s*([\d.]+)\s*(k)?\s*Ohm', t):
                pin = (m.group(1) or '').upper()
                d[pin] = float(m.group(2)) * (1000.0 if m.group(3) else 1.0)
            if not d:
                continue
            sel_hi = bool(re.search(r'(?i)VILIM_SEL\s*=\s*VIN\b|VILIM_SEL\s*=\s*high', t))
            if 'HI' in d and (sel_hi or 'SET' not in d):
                return d, 'HI'
            if 'SET' in d:
                return d, 'SET'
            return d, ''
        return {}, ''

    pairs = []  # (current A, resistor Ohm, line, label, pin: SET / HI / LO / '')
    for k, (i, c, h) in enumerate(rows):
        j = plain(' '.join(c))
        m = re.search(r'R\s*\(?\s*(?:ILIM(?:_SET|_LO|_HI)?)\s*\)?\s*=\s*([\d.]+)\s*(k\s*[ΩωΩ]|k|Ω|ω)', j)
        if not m:
            continue
        rr = _ohm(float(m.group(1)), m.group(2).replace(' ', ''))
        if rr is None:
            continue
        tt = _typed((i, c, h), h)
        if tt is None:
            continue
        u = _near_unit(rows, k, [r'm?a'])
        a = _amp_a(tt, u)
        if a is not None and 1e-3 <= a <= 100.0:
            ju = j.upper()
            pin = 'HI' if '_HI' in ju else ('LO' if '_LO' in ju else ('SET' if '_SET' in ju else ''))
            pairs.append((a, rr, i, _row_label(k), pin))
    shorts = [p for p in pairs if _is_cur(p[3]) and _is_short(p[3])]
    valid = [p for p in pairs if _is_cur(p[3]) and not _is_short(p[3])]
    # the headline is the typical at the EC table's default RILIM setting (TPS2511 RILIM_SET = 22.1 kOhm -> 2.3 A;
    # TPS2543 VILIM_SEL = VIN, RILIM_HI = 20 kOhm -> 2.51 A); the other settings of the same pin come next, then the
    # other pin's settings, each in table order. A part without such a default keeps the non-short rows first.
    defaults, dflt_pin = _ec_rilim_default()
    r_def = defaults.get(dflt_pin)
    ordered = None
    if r_def is not None:
        prim = next((p for p in pairs if p[4] == dflt_pin and abs(p[1] - r_def) <= 0.02 * r_def), None)
        if prim is not None:
            rest = [p for p in pairs if p is not prim]
            ordered = [prim] + [p for p in rest if p[4] == dflt_pin] + [p for p in rest if p[4] != dflt_pin]
    use = ordered if ordered is not None else (valid if valid else shorts[:1])
    if use:
        for n, key in enumerate(['', '2', '3']):
            if n >= len(use):
                break
            a, rr, ln, _lab, _pin = use[n]
            put('ilim' + key, a, 'A', ln)
            put('r_ilim' + key, rr, 'Ohm', ln)
    if shorts:
        # the md has IOS short-circuit current-limit rows; a headline that is itself an IOS row is flagged `ilim_ios`
        put('ilim_short', 1.0, 'flag', shorts[0][2])
        if use and _is_short(use[0][3]):
            put('ilim_ios', 1.0, 'flag', use[0][2])

    # ---- current-limit / circuit-breaker timeout (a row that names another ordering variant, e.g. TPS25944 only, is
    # not this part's figure)
    fam_tok = re.search(r'[A-Z]{3}\d{5}[A-Z]?', mpn.upper())
    fam_tok = fam_tok.group(0) if fam_tok else ''
    for (i, c, h) in rows:
        j = plain(' '.join(c[:2]))
        jj = plain(' '.join(c))
        if fam_tok and re.search(r'[A-Z]{3}\d{5}', jj) and fam_tok not in jj.upper():
            continue
        if not re.search(r'(?i)Maximum duration in current limit|Circuit.?breaker.*(timeout|delay)|Current.?limit.?timeout|t\s*CL\b|t\s*CB\b|output current limit timeout', j):
            continue
        tt = typ_of((i, c, h), h)
        if tt is None:
            continue
        u = None
        for x in c:
            uu = plain(x).lower().replace('µ', 'u').replace('μ', 'u')
            if uu in ('ms', 'us', 's'):
                u = uu
                break
        if u is None:
            continue
        t = _time_s(tt, u)
        if t is not None and 1e-6 <= t <= 10.0:
            put('t_flt', t, 's', i)
            break

    # ---- output discharge path (QOD): flag + resistance when the datasheet gives one. A DP/DM shorting resistance
    # (RDCHG_SHORT, RDPM_SHORT) is a USB charging-port figure, not an output discharge: only a whole-token RDIS /
    # RDCHG, "discharge resistance" or "output discharge" counts. A flag the md does not support is 0 and cites the
    # first line of the electrical-characteristics section, the table that was searched (see the file header).
    qod = None
    for k, (i, c, h) in enumerate(rows):
        j = plain(' '.join(c))
        if re.search(r'(?i)^\s*QOD\b|output discharge|\bRDIS\b|\bRDCHG\b|discharge resistance', j):
            qod = i
        if re.search(r'(?i)\bRDIS\b|\bRDCHG\b|discharge resistance|Output discharge path', j):
            tt = typ_of((i, c, h), h)
            u = None
            for x in c:
                uu = plain(x).lower()
                if uu in ('ω', 'w', 'kω', 'kw', 'kohm', 'kohm', 'ohm', 'k'):
                    u = uu
                    break
            if tt is not None and u is not None:
                r = _ohm(tt, u)
                if r is not None and 1.0 <= r <= 1e6:
                    put('rdis', r, 'Ohm', i)
                    qod = qod if qod is not None else i
    if qod is None:
        for i, l in enumerate(lines):
            if re.search(r'(?i)output discharge|quick output discharge|\bQOD\b', l):
                qod = i
                break
    put('qod', 1.0 if qod is not None else 0.0, 'flag', qod if qod is not None else section_line(lines))

    keys = ['ron', 't_rise']
    if not any(k in v for k in ('von', 'ven_min', 'ven_max', 'ven_fall')):
        keys.append('von')
    if is_efuse:
        keys += ['ilim', 'r_ilim']
    miss = [k for k in keys if k not in v]
    if 'slew_on' in v and 't_rise' not in v and 't_rise' in miss:
        # the datasheet gives a slew rate (V/us), not a rise time: not a guessed time, reported in the note instead
        miss.remove('t_rise')
    return v, miss

# ---------------------------------------------------------------- family: supervisor / reset
def supervisor(lines, mpn, pins=()):
    """Voltage supervisor: reset threshold, hysteresis, reset timeout, output type (open-drain / push-pull) and
    polarity, input range. Numbers only; flags are numbers (0/1)."""
    v = {}
    rows = table_scan(lines)
    up = mpn.upper()

    def put(k, val, unit, ln):
        if val is not None and ln is not None:
            v[k] = {'v': val, 'unit': unit, 'line': ln}

    # ---- reset threshold: the part-number suffix X P YY encodes X.YY volts (4P63, 3P08, 2P32); use a table typ
    # value equal to it when the md has one (LM3724), else the threshold named in the md text (LM3704 feature list)
    m = re.search(r'(\d)P(\d{2})', up)
    target = None
    if m:
        target = float(f"{m.group(1)}.{m.group(2)}")
    vth = None
    if target is not None:
        for (i, c, h) in rows:
            tt = typ_of((i, c, h), h)
            if tt is None or abs(tt - target) >= 0.015:
                continue
            j = plain(' '.join(c))
            if 'reset' in j.lower() or 'LM' in j:
                vth = (tt, i)
                break
    if vth is None and target is not None:
        pat = re.escape(f"{target:.2f}") + r'\s*V'
        for i, l in enumerate(lines):
            if re.search(r'(?i)available\s+threshold|reset\s+threshold|threshold\s+voltage', l) and re.search(pat, l):
                vth = (target, i)
                break
    if vth is None:
        for (i, c, h) in rows:
            if re.search(r'(?i)reset\s+threshold', plain(' '.join(c[:2]))):
                tt = typ_of((i, c, h), h)
                if tt is not None and 0.5 <= tt <= 10.0:
                    vth = (tt, i)
                    break
    if vth is not None:
        put('vth', vth[0], 'V', vth[1])
        vr = vth[0]

    # ---- reset threshold hysteresis: a factor of VRST (0.0032 x VRST), or a numeric mV row
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if not re.search(r'(?i)reset\s+threshold\s+hysteresis', j):
            continue
        mf = re.search(r'(\d+(?:\.\d+)?)\s*[×x*]\s*V\s*RST', j)
        if mf and 'vth' in v:
            put('hys', float(mf.group(1)) * v['vth']['v'], 'V', i)
            break
        tt = typ_of((i, c, h), h)
        if tt is not None:
            u = _near_unit(rows, list(rows).index((i, c, h)), [r'mv', r'v'])
            if u == 'mv':
                put('hys', tt * 1e-3, 'V', i)
            elif u == 'v':
                put('hys', tt, 'V', i)
            break

    # ---- reset timeout (active timeout period)
    for k, (i, c, h) in enumerate(rows):
        j = plain(' '.join(c[:2]))
        if not re.search(r'(?i)t\s*RP\b|Reset\s+(Active\s+)?(Time.?out|Timeout)\s+Period|Reset\s+time.?out\s+period', j):
            continue
        tt = typ_of((i, c, h), h)
        if tt is None:
            continue
        u = None
        for x in c:
            uu = plain(x).lower().replace('µ', 'u').replace('μ', 'u')
            if uu in ('ms', 'us', 's'):
                u = uu
                break
        if u is None:
            continue
        t = _time_s(tt, u)
        if t is not None and 1e-6 <= t <= 100.0:
            put('delay', t, 's', i)
            break

    # ---- output type: open-drain vs push-pull
    fam = up[:6]
    toks = set(re.findall(r'\b[A-Z]{2}\d{4}\b', '\n'.join(lines)))
    others = toks - {fam}
    has_voh = False
    has_leak = False
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if re.search(r'(?i)^\s*VOH\b|Output\s+Voltage\s+High', j):
            if fam in j.upper() or not any(o in j.upper() for o in others):
                has_voh = True
        if re.search(r'(?i)leakage', j) and fam in j.upper():
            has_leak = True
    # when the md says the family comes in both open-drain and push-pull configurations, an output row that does not
    # name this ordering code cannot say which configuration it is: leave the flag missing rather than guess
    both = bool(re.search(r'(?i)open.?drain', '\n'.join(lines))) and bool(re.search(r'(?i)push.?pull', '\n'.join(lines)))
    fam_voh = any(re.search(r'(?i)^\s*VOH\b|Output\s+Voltage\s+High', plain(' '.join(c))) and fam in plain(' '.join(c)).upper() for (i, c, h) in rows)
    fam_leak = any(re.search(r'(?i)leakage', plain(' '.join(c))) and fam in plain(' '.join(c)).upper() for (i, c, h) in rows)
    if both:
        if fam_voh:
            ln = next((i for (i, c, h) in rows if re.search(r'(?i)^\s*VOH\b|Output\s+Voltage\s+High', plain(' '.join(c))) and fam in plain(' '.join(c)).upper()), 0)
            put('open_drain', 0.0, 'flag', ln)
        elif fam_leak:
            ln = next((i for (i, c, h) in rows if re.search(r'(?i)leakage', plain(' '.join(c))) and fam in plain(' '.join(c)).upper()), 0)
            put('open_drain', 1.0, 'flag', ln)
    elif has_voh:
        ln = next((i for (i, c, h) in rows if re.search(r'(?i)^\s*VOH\b|Output\s+Voltage\s+High', plain(' '.join(c)))), 0)
        put('open_drain', 0.0, 'flag', ln)
    elif has_leak:
        ln = next((i for (i, c, h) in rows if re.search(r'(?i)leakage', plain(' '.join(c))) and fam in plain(' '.join(c)).upper()), 0)
        put('open_drain', 1.0, 'flag', ln)

    # ---- output polarity: an explicit active-low/high phrase, or a RESET pin description that pulses/stays low/high
    # (the power-fail outputs PFO/LLO also "remain high"; only lines that name RESET count). A figure caption or a
    # functional-description sentence is not a polarity statement: the pulse/stay/remain wording must be in a table
    # row (the pin or electrical table), and a line that talks about the watchdog is skipped.
    for i, l in enumerate(lines):
        s = ' '.join(l.split())
        if re.search(r'(?i)figure\s+\d|watchdog', s):
            continue
        if re.search(r'(?i)active.?low', s):
            put('active_high', 0.0, 'flag', i)
            break
        if re.search(r'(?i)active.?high', s):
            put('active_high', 1.0, 'flag', i)
            break
        if s.startswith('|') and 'RESET' in s and re.search(r'(?i)(pulses|stays|remains|is)\s+(low|high)', s):
            put('active_high', 0.0 if re.search(r'(?i)(pulses|stays|remains|is)\s+low', s) else 1.0, 'flag', i)
            break

    # ---- input range (pure numeric cells only; a VCC row's conditions carry temperature ranges)
    for i, l in enumerate(lines):
        if not l.strip().startswith('|'):
            continue
        c = cells(l)
        j = plain(' '.join(c))
        if re.search(r'(?i)VCC\s+Range|Operating\s*voltage|Operatingvoltage|Operating\s+supply\s+voltage', j):
            nums = [float(x) for x in (plain(y).strip('*') for y in c) if re.fullmatch(r'\d+(?:\.\d+)?', x)]
            nums = [n for n in nums if 0.4 <= n <= 80.0]
            if len(nums) >= 2:
                put('vin_min', min(nums), 'V', i)
                put('vin_max', max(nums), 'V', i)
                break

    keys = ['vth', 'hys', 'delay', 'open_drain', 'active_high']
    return v, [k for k in keys if k not in v]

# ---------------------------------------------------------------- family: low-dropout linear regulators
def _ldo_vout(mpn):
    """Fixed output voltage from the part-number suffix (checked against the md before use)."""
    u = re.sub(r'_(?:TRANS|1|A)$', '', mpn.upper())
    for pat in [r'TLV1117LV(\d{2})$', r'NCV8774DT(\d{2})$', r'TPS715A(\d{2})$', r'TPS799L(\d{2})$', r'TPS731(\d{2})$', r'TPS783(\d{2})$']:
        m = re.search(pat, u)
        if m:
            return int(m.group(1)) / 10.0
    m = re.search(r'TPS793(\d{2,3})$', u)
    if m:
        d = m.group(1)
        return int(d) / 10.0 if len(d) == 2 else int(d) / 100.0
    return None

def _ldo_mapped(pins, mpn):
    """True when the pins select one of the engine `ldo` variants the records cover: fixed3 [IN, GND, OUT] or a
    5-pin part with IN, OUT, GND/GND_1, EN/VEN and one extra pin in {NR, NR_FB, GND_2, ADJ, FB}. The other 54
    LDOs (4-pin EN, P_-named, 6+ pins, VSET/FB select, INH, dual/VTT) have no engine variant and are not extracted."""
    up = [str(x).upper().replace('_', '') for x in pins]
    if len(up) == 3:
        return any(x in ('IN', 'VIN') for x in up) and any(x in ('OUT', 'VOUT') for x in up) and 'GND' in up
    if len(up) == 5:
        en = any(x in ('EN', 'VEN') for x in up)
        inp = any(x in ('IN', 'VIN') for x in up)
        outp = any(x in ('OUT', 'VOUT') for x in up)
        gnds = [x for x in up if x in ('GND', 'GND1')]
        if not (en and inp and outp and len(gnds) == 1):
            return False
        rest = [x for x in up if x not in (('EN', 'VEN', 'IN', 'VIN', 'OUT', 'VOUT', 'GND', 'GND1'))]
        return len(rest) == 1 and rest[0] in ('NR', 'NRFB', 'GND2', 'ADJ', 'FB')
    return False

def ldo(lines, mpn, pins=()):
    """Low-dropout regulator: output voltage (fixed, from the suffix verified in the md; or reference for an
    adjustable part), dropout at its test current, current limit, quiescent current, line/load regulation, PSRR,
    enable threshold and input range. Only typical values (or a documented minimum for the current limit / enable
    threshold, flagged by the key name) are taken; anything else stays missing."""
    v = {}
    rows = table_scan(lines)
    up = [str(p).upper().replace('_', '') for p in pins]
    base = re.sub(r'_(?:TRANS|1|A)$', '', mpn.upper())
    # NR_FB is the noise-reduction pin on fixed parts and the feedback pin on the adjustable '01' parts
    adj = any(p in ('FB', 'ADJ', 'VSETFB') for p in up) or ('NRFB' in up and base.endswith('01'))
    has_en = any(p.startswith('EN') or p == 'VEN' for p in up)

    def put(k, val, unit, ln):
        if val is not None and ln is not None:
            v[k] = {'v': val, 'unit': unit, 'line': ln}

    def other_variant(j):
        return bool(re.search(r'\bTPS7\d{3,4}\b|\bLP38\d{3}\b', j)) and (mpn[:7].upper() not in j.upper())

    line_rows = {i: (i, c, h) for (i, c, h) in rows}

    def variant_condition(c, vout):
        """A row that lists output-voltage variants and one condition per variant ("3.3 V / 5.0 V" beside
        "Vin= 4.5 V to 28 V / Vin= 6 V to 28 V"): the condition text for this part's output, else None."""
        if vout is None:
            return None
        for a in range(len(c)):
            la = [plain(x) for x in c[a].split('<br>')]
            if len(la) < 2:
                continue
            vs = []
            for x in la:
                m = re.match(r'^\s*([\d.]+)\s*V\s*$', x)
                if not m:
                    break
                vs.append(float(m.group(1)))
            if len(vs) != len(la):
                continue
            for b in range(a + 1, len(c)):
                lb = [plain(x) for x in c[b].split('<br>')]
                if len(lb) == len(la):
                    for k, vv in enumerate(vs):
                        if abs(vv - vout) < 0.06:
                            return lb[k]
        return None

    # ---- output voltage (fixed) or reference (adjustable)
    if not adj:
        target = _ldo_vout(mpn)
        if target is not None:
            pats = [r'(?<![\d.])' + re.escape(f'{target:.2f}') + r'[\s|]*V', r'(?<![\d.])' + re.escape(f'{target:.1f}') + r'[\s|]*V', re.escape(f'{target:.1f}') + r'-V']
            if abs(target - round(target)) < 1e-9:
                pats.append(r'(?<![\d.])' + str(int(round(target))) + r'[\s|]*V')
            key = re.sub(r'_(?:TRANS|1|A)$', '', mpn.upper())[:7]
            tv = re.escape(f'{target:.2f}') if abs(target * 100 - round(target * 100)) > 1e-9 else re.escape(f'{target:.1f}')
            best = None
            for i, l in enumerate(lines):
                # the output voltage must be stated as an output (VOUT/Output/option) on this line, or paired with
                # the part number; a VIN = x V test condition is not an output voltage
                out_ok = False
                if any(re.search(p, l) for p in pats):
                    # "VOUT(nom) + 1.5 V" is a VIN test-condition offset (VIN = VOUT + 1.5 V), not an output statement
                    if re.search(r'(?i)(?:VOUT(?:\s*\(?nom\)?)?|output)[^+\-–]{0,45}?' + tv + r'\s*\|?\s*V', l):
                        out_ok = True
                    if target <= 3.3 and re.search(r'(?<![\d.])' + tv + r'\s*\|?\s*V\s*[≤<]\s*VOUT', l):
                        out_ok = True
                    if re.search(r'(?i)(?:' + re.escape(mpn[:7].upper()) + r')', l.upper()):
                        out_ok = True
                if out_ok:
                    score = 3 if (mpn in l or mpn.lower() in l.lower()) else (2 if re.search(r'(?i)output|VOUT', l) else 1)
                    if best is None or score > best[0]:
                        best = (score, float(target), i)
            if best is not None:
                put('vset', target, 'V', best[2])
    else:
        for (i, c, h) in rows:
            j = plain(' '.join(c))
            if re.search(r'(?i)internal reference|reference voltage|\bVREF\b|\bVFB\b', j) and not re.search(r'(?i)adjustable version only', j):
                tt = typ_of((i, c, h), h)
                if tt is not None and 0.8 <= tt <= 2.0:
                    put('vref', tt, 'V', i)
                    break
        # TPS78001 / TPS79901 / TPS78601 rows say "(adjustable version only)" / name the part: accept a reference
        # value from the internal-reference row when it is the part's own reference
        if 'vref' not in v:
            for (i, c, h) in rows:
                j = plain(' '.join(c))
                if re.search(r'(?i)internal reference|reference voltage', j):
                    tt = typ_of((i, c, h), h)
                    if tt is not None and 0.8 <= tt <= 2.0 and (not other_variant(j) or mpn[:7].upper() in j.upper()):
                        put('vref', tt, 'V', i)
                        break
    vout = v.get('vset', v.get('vref', {})).get('v')

    # ---- dropout voltage at its test current
    drop = None
    if re.match(r'TLV1117LV', mpn.upper()) and vout is not None:
        c1 = []
        for (i, c, h) in rows:
            j = plain(' '.join(c))
            if not re.search(r'(?i)IOUT\s*=\s*1\s*A', j):
                continue
            tt = typ_of((i, c, h), h)
            if tt is not None and 50.0 <= tt <= 1500.0:
                c1.append((tt, i))
        if c1:
            drop = (c1[0] if vout < 3.3 else c1[-1])
    if drop is None and vout is not None:
        k0 = next((k for k, (i, c, h) in enumerate(rows) if re.search(r'(?i)dropout|VDO|\bDO\b', plain(' '.join(c[:2])))), None)
        if k0 is not None:
            qual = None
            for k in range(max(0, k0 - 4), min(len(rows), k0 + 6)):
                i, c, h = rows[k]
                j = plain(' '.join(c))
                if other_variant(j):
                    continue
                tt = typ_of((i, c, h), h)
                if tt is None or not (5.0 <= tt <= 1500.0):
                    continue
                if not re.search(r'(?i)(^|\s)mv\s*$', ' '.join(plain(x) for x in c)):
                    continue
                cur = _current_of(j)
                if cur is None:
                    continue
                cur_a = cur
                if not (1e-4 <= cur_a <= 5.0):
                    continue
                # a VOUT(nom) <= x row applies to an output at or below x; a >= x row at or above x. An adjustable
                # part is checked at its reference (vout = vref), which is the lowest output it can regulate.
                qm = re.search(r'V(?:OUT)?(?:\s*\(?nom\)?)?\s*(?:≥|>=)\s*([\d.]+)', j)
                ql = re.search(r'V(?:OUT)?(?:\s*\(?nom\)?)?\s*(?:≤|<=)\s*([\d.]+)', j)
                qm = qm or re.search(r'\b(\d\.\d)\s*V\b', plain(' '.join(c[:2])))
                if qm:
                    qual = float(qm.group(1))
                if ql and vout <= float(ql.group(1)):
                    drop = (tt, i)
                    break
                if qual is not None and vout >= qual:
                    drop = (tt, i)
                    break
                if qual is None and ql is None:
                    drop = (tt, i)
                    break
    if drop is not None:
        cur_a = _current_of(plain(' '.join(cells(lines[drop[1]]))))
        if cur_a is not None:
            put('vdo', drop[0] * 1e-3, 'V', drop[1])
            put('i_vdo', cur_a, 'A', drop[1])
    if 'vdo' not in v and vout is not None:
        # feature bullet: "Low Dropout: 200 mV at 150 mA" (a typical at its own test current; the table may give
        # only a maximum for this part)
        for i, l in enumerate(lines):
            m = re.search(r'(?i)dropout[^0-9]{0,24}(\d+(?:\.\d+)?)\s*mV\s*at\s*(\d+(?:\.\d+)?)\s*mA', l)
            if not m:
                continue
            tt = float(m.group(1))
            cur_a = float(m.group(2)) * 1e-3
            if 5.0 <= tt <= 1500.0 and 1e-4 <= cur_a <= 5.0:
                put('vdo', tt * 1e-3, 'V', i)
                put('i_vdo', cur_a, 'A', i)
                break

    # ---- current limit: typical, else a documented minimum
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if other_variant(j):
            continue
        if not re.search(r'(?i)current limit|\bILIM\b|\bICL\b', j):
            continue
        if re.search(r'(?i)short.?circuit|foldback|fast.?trip|reverse', j):
            continue
        tt = typ_of((i, c, h), h)
        u = _unit_cell(c) or _near_unit(rows, list(rows).index((i, c, h)), [r'm?a', r'u?a'])
        a = _amp_a(tt, u) if tt is not None else None
        if a is not None and 0.05 <= a <= 20.0:
            put('ilim', a, 'A', i)
            break
        mm = _minmax_cell((i, c, h), h)
        a_unit = 'A' if u == 'a' else 'mA'
        cand = [x for x in mm if (0.05 <= x <= 20.0 if a_unit == 'A' else 50.0 <= x <= 20000.0)]
        if cand and tt is None:
            a = _amp_a(min(cand), a_unit)
            if a is not None and 0.05 <= a <= 20.0:
                put('ilim_min', a, 'A', i)
                break

    # ---- quiescent / ground-pin current (typical only). "Groundpin current" (no space) is the TI IGND row; a TI
    # table can put the typical on the continuation line just above the label row (170 uA above "Quiescent current
    # (GND current)"); a feature/title IQ bullet is used when the table gives no typical at all.
    #
    # The quiescent current is the no-load or lowest-load row. A table can carry two ground-current rows under one
    # label: the no-load row (IOUT = 0 mA, e.g. 420 nA) and a full-load row (IOUT = 150 mA, e.g. 5 uA or 8 uA); a
    # row at full load is a different measurement and is never iq. The rows are compared by the load their test
    # condition states (the lower bound of a range), and a row at the highest load the table names is dropped.
    all_loads = [x for (_, rc, _) in rows for x in _loads_a(plain(' '.join(rc)))]
    max_load = max(all_loads) if all_loads else None
    best = None  # (key, value A, line, label row k, continuation?)
    for k, (i, c, h) in enumerate(rows):
        j = plain(' '.join(c))
        if other_variant(j) or plain(c[0]).startswith('**'):
            continue
        if not re.search(r'(?i)^\s*IQ\b|quiescent\s+current|ground\s*pin\s*current|ground\s+current|quiescent|\(IQ\)|g\s*pn\s+current|pn\s+current', j):
            continue
        if re.search(r'(?i)shutdown|disabled|leakage|logic', j):
            continue
        # the label row, a continuation row directly above it (empty label cells), and a no-load row directly above
        # it (a row whose own load statement is lower than the label row's; a garbled OCR label can split the two
        # rows of one ground-current pair) are the candidates
        cands = [(i, c, h, False)]
        if (i - 1) in line_rows:
            pi, pc, ph = line_rows[i - 1]
            pj = plain(' '.join(pc))
            prev_loads = _loads_a(pj)
            row_loads = _loads_a(j)
            lower_load = bool(prev_loads) and bool(row_loads) and min(prev_loads) < min(row_loads) and not re.search(r'(?i)shutdown|disabled|leakage|logic', pj)
            if (not plain(pc[0]) and not plain(pc[1])) or lower_load:
                cands.append((pi, pc, ph, True))
        if (i + 1) in line_rows:
            ni, nc, nh = line_rows[i + 1]
            nj = plain(' '.join(nc))
            next_loads = _loads_a(nj)
            row_loads = _loads_a(j)
            lower_next = bool(next_loads) and bool(row_loads) and min(next_loads) < min(row_loads) and not re.search(r'(?i)shutdown|disabled|leakage|logic|\bVEN\b', nj)
            if not plain(nc[0]) and not plain(nc[1]) and lower_next:
                cands.append((ni, nc, nh, True))
        for (ri, rc, rh, cont) in cands:
            tt = typ_of((ri, rc, rh), rh)
            if tt is None:
                continue
            u = _unit_cell(rc)
            if u not in ('a', 'ma', 'ua', 'na'):
                # the unit may sit on the label row (TI splits the IGND row) or only as a microampere cell nearby
                ul = _unit_cell(c)
                if ul in ('a', 'ma', 'ua', 'na'):
                    u = ul
                else:
                    near = [_unit_cell(rows[x][1]) for x in range(max(0, k - 4), min(len(rows), k + 5))]
                    u = 'ua' if 'ua' in near else None
            a = _amp_a(tt, u)
            if a is None or not (1e-7 <= a <= 0.1):
                continue
            ls = _loads_a(plain(' '.join(rc)))
            if not ls:
                ls = _loads_a(j)
            load = min(ls) if ls else None
            if load is not None and max_load and load >= 0.9 * max_load:
                continue  # a full-load row is never the quiescent current
            key = (0 if load is None else 1, load if load is not None else 0.0, 1 if cont else 0)
            if best is None or key < best[0]:
                best = (key, a, ri)
    if best is not None:
        put('iq', best[1], 'A', best[2])
    if 'iq' not in v:
        # feature bullet first ("Low Quiescent Current (IQ): 500 nA", "Low IQ: 40 uA"), then a "500-nA IQ" title
        for i, l in enumerate(lines):
            m = re.search(r'(?i)(?:quiescent\s+current\s*\(?IQ\)?\s*[:\-]?\s*|low\s+IQ\s*:\s*|\bIQ\s*[:\-]\s*)(\d+(?:\.\d+)?)\s*(nA|uA|µA|μA|mA|A)\b', l)
            if m:
                a = _amp_a(float(m.group(1)), m.group(2).lower().replace('µ', 'u').replace('μ', 'u'))
                if a is not None and 1e-7 <= a <= 0.1:
                    put('iq', a, 'A', i)
                    break
        if 'iq' not in v:
            for i, l in enumerate(lines):
                m = re.search(r'(?i)(\d+(?:\.\d+)?)\s*-?\s*nA\s+IQ\b', l)
                if m:
                    a = _amp_a(float(m.group(1)), 'na')
                    if a is not None and 1e-7 <= a <= 0.1:
                        put('iq', a, 'A', i)
                        break

    # ---- PSRR (typical; the row must name no other variant; a fixed-output part needs the row's VOUT to be its own
    # output, an adjustable part accepts the row's test output; else a "High PSRR" feature bullet gives the figure)
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if other_variant(j) or not re.search(r'(?i)\bPSRR\b|ripple rejection|power.?supply rejection', j):
            continue
        tt = typ_of((i, c, h), h)
        if tt is None or not (10.0 <= tt <= 120.0):
            continue
        mq = re.search(r'VOUT.*?=\s*([\d.]+)\s*V', j)
        if mq and not adj and (vout is None or abs(float(mq.group(1)) - vout) > 0.06):
            continue
        put('psrr_db', tt, 'dB', i)
        break
    if 'psrr_db' not in v:
        for i, l in enumerate(lines):
            m = re.search(r'(?i)High\s+PSRR[^0-9]{0,4}(\d+(?:\.\d+)?)\s*dB(?:\s*at\s*(\d+(?:\.\d+)?)\s*(?:kHz|Hz))?', l)
            if m:
                tt = float(m.group(1))
                if 10.0 <= tt <= 120.0:
                    put('psrr_db', tt, 'dB', i)
                    break

    # ---- line regulation
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if other_variant(j) or not re.search(r'(?i)line\s*reg|linereg|line regulation|ΔVO\(ΔVI\)|∆V|ΔVOUT.*ΔVIN|ΔVOUT/ΔVIN', j):
            continue
        tt = typ_of((i, c, h), h)
        if tt is None:
            continue
        cellu = [_unit_cell([x]) for x in c]
        # a %/V slope is a typical figure too (and it is not a millivolt row); for an adjustable part the record
        # converts it at the reference (vout = vref)
        if re.search(r'%\s*/\s*V', j) or '%/v' in [x for x in cellu if x]:
            if tt > 1.0:
                continue  # above 1 %/V a regulator misses its own 2 % accuracy over the input range: a misprint (5 for 0.05)
            if vout is not None:
                put('line_pct_v', tt, '%/V', i)
                break
            continue
        if any('%' in plain(x) for x in c[2:]):
            continue  # a +-x % specification over a range is a bound, not a typical millivolt figure
        # a row that lists output-voltage variants with one condition per variant ("3.3 V / 5.0 V" beside
        # "Vin= 4.5 V to 28 V / Vin= 6 V to 28 V"): use this part's own condition line
        cond = variant_condition(c, vout)
        je = cond if cond else j
        m = re.search(r'VOUT(?:\s*\(?nom\)?)?\s*\+\s*([\d.]+)\s*V?\s*[≤<]\s*VIN\s*[≤<]\s*([\d.]+)\s*V', je)
        if m and vout is not None:
            low = vout + float(m.group(1)); high = float(m.group(2))
            if high > low + 0.1:
                put('line_reg', tt * 1e-3, 'V', i)
                put('line_dvin', high - low, 'V', i)
                put('line_vmid', 0.5 * (low + high), 'V', i)
                break
        m = re.search(r'Vin\s*=\s*([\d.]+)\s*V?\s*to\s*([\d.]+)\s*V', je)
        if m:
            low = float(m.group(1)); high = float(m.group(2))
            if high > low + 0.1:
                put('line_reg', tt * 1e-3, 'V', i)
                put('line_dvin', high - low, 'V', i)
                put('line_vmid', 0.5 * (low + high), 'V', i)
                break
    # ---- load regulation
    for (i, c, h) in rows:
        j = plain(' '.join(c))
        if other_variant(j) or not re.search(r'(?i)load regulation|ΔVO\(ΔIO\)|ΔVOUT.*ΔIOUT|ΔVOUT/ΔIOUT', j):
            continue
        tt = typ_of((i, c, h), h)
        if tt is None:
            continue
        m = re.search(r'%\s*/\s*mA', j)
        if m and vout is not None:
            put('load_pct_ma', tt, '%/mA', i)
            break
        if any('%' in plain(x) for x in c[2:]):
            continue  # a +-x % specification is a bound, not a typical millivolt figure
        jn = j.replace('μ', 'u').replace('µ', 'u')
        cs = re.findall(r'([\d.]+)\s*(mA|uA|A)\b', jn)

        def to_a(x, u):
            u = u.lower()
            return float(x) * (1e-3 if u == 'ma' else (1e-6 if u == 'ua' else 1.0))
        if len(cs) >= 2:
            lo = to_a(cs[0][0], cs[0][1]); hi = to_a(cs[1][0], cs[1][1])
            if hi > lo and hi - lo <= 20.0:
                put('load_reg', tt * 1e-3, 'V', i)
                put('load_di', hi - lo, 'A', i)
                break
    # ---- enable threshold (high-level / VEN(HI) / VHI): typical, else a documented minimum
    if has_en:
        for (i, c, h) in rows:
            j = plain(' '.join(c))
            if other_variant(j):
                continue
            if not re.search(r'(?i)^\s*VEN\s*\(?HI\)?|VEN\(HI\)|\bVHI\b|High.?level enable|enable high|enable threshold|Enable voltage|VSEThigh', j):
                continue
            tt = typ_of((i, c, h), h)
            if tt is not None and 0.4 <= tt <= 10.0:
                put('ven', tt, 'V', i)
                break
            mm = _minmax_cell((i, c, h), h)
            cand = [x for x in mm if 0.4 <= x <= 10.0]
            if cand:
                put('ven_min', min(cand), 'V', i)
                break

    # ---- input range (an electrical-table row with a V unit and short cells; a pin-description row such as "IN ...
    # This is the input supply voltage to the regulator" has a prose cell and no V unit and is not an input range)
    for i, l in enumerate(lines):
        if not l.strip().startswith('|'):
            continue
        c = cells(l)
        j = plain(' '.join(c))
        if re.search(r'(?i)^\s*VIN\b|^\s*VI\b|Input voltage|Input supply voltage|Operating input voltage', j) and not re.search(r'(?i)output|logic|enable|absolute|feedback|\bFB\b', j):
            if not any(plain(x) == 'V' for x in c):
                continue
            if any(len(plain(x)) > 40 for x in c):
                continue
            nums = [float(x) for x in (plain(y).strip('*') for y in c) if re.fullmatch(r'\d+(?:\.\d+)?', x)]
            nums = [n for n in nums if 1.0 <= n <= 40.0]
            if len(nums) >= 2 and max(nums) > min(nums) + 0.5:
                put('vin_min', min(nums), 'V', i)
                put('vin_max', max(nums), 'V', i)
                break

    keys = ['vref' if adj else 'vset', 'vdo', 'ilim', 'iq', 'psrr_db', 'line_reg', 'load_reg']
    if has_en:
        keys.append('ven')
    miss = []
    for k in keys:
        if k == 'ilim':
            if 'ilim' not in v and 'ilim_min' not in v:
                miss.append(k)
        elif k == 'ven':
            if 'ven' not in v and 'ven_min' not in v:
                miss.append(k)
        elif k == 'line_reg':
            if not any(x in v for x in ('line_reg', 'line_pct_v')):
                miss.append(k)
        elif k == 'load_reg':
            if not any(x in v for x in ('load_reg', 'load_pct_ma')):
                miss.append(k)
        elif k not in v:
            miss.append(k)
    return v, miss

# ---------------------------------------------------------------- test conditions and corrected readings
CONDITIONS = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'encrypted_conditions.json')

def conditions(doc, lines, table):
    """The hand-read figures of `doc` ({key: {v, unit, line}}, 0-based lines): the test condition a figure is measured at, and
    readings that go over the rule's. Each names the printed text on its line; a text that is not there raises."""
    out = {}
    for k, (v, unit, line, token) in table.get(doc, {}).items():
        if not (0 < line <= len(lines) and token and token in lines[line - 1]):
            raise ValueError('%s %s: "%s" is not on line %d' % (doc, k, token, line))
        out[k] = {'v': v, 'unit': unit, 'line': line - 1}
    return out

# ---------------------------------------------------------------- plan -> facts
FAMILIES = {
    'gatedrv': ('gatedrv', gate_driver),
    'diode': ('two_terminal', two_terminal),
    'vref/reg-ref': ('reference', reference),
    'nmos-power': ('mosfet', mosfet),
    'gate-tri_buf_p': ('tri_buffer', tri_buffer),
    'loadsw': ('loadsw', loadsw),
    'supervisor': ('supervisor', supervisor),
    'ldo': ('ldo', ldo),
}

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--plan', required=True)
    ap.add_argument('--md', required=True)
    ap.add_argument('--out', required=True)
    ap.add_argument('--only', default='', help='comma-separated template names to extract (default: all built)')
    a = ap.parse_args()
    with open(a.plan, encoding='utf-8') as fh:
        plan = json.load(fh)
    with open(CONDITIONS, encoding='utf-8') as fh:
        cond = json.load(fh)['docs']
    only = {x.strip() for x in a.only.split(',') if x.strip()}
    cache = {}
    parts = {}
    skipped = []
    for p in plan['parts']:
        tpl = p['template']
        if tpl not in FAMILIES:
            continue
        if only and tpl not in only:
            continue
        if tpl == 'ldo' and not _ldo_mapped(p.get('pins') or [], p['mpn']):
            continue  # no engine ldo variant: reported as "no engine variant", no facts needed
        fam, fn = FAMILIES[tpl]
        doc = p['doc']
        path = os.path.join(a.md, doc)
        if doc not in cache:
            with open(path, encoding='utf-8', errors='replace') as fh:
                txt = fh.read()
            lines = txt.splitlines()
            m = re.match(r'<!--\s+\S+\s+.+?\s+sha\s+\S+\s+pages\s+\[(.*?)\]\s+identity', lines[0]) if lines else None
            pages = [int(x) for x in m.group(1).split(',')] if m and m.group(1).strip() else []
            cache[doc] = (lines, page_map(lines, pages), pages)
        lines, pm, pages = cache[doc]
        vals, miss = fn(lines, p['mpn'], p.get('pins') or [])
        if not vals:
            skipped.append((p['mpn'], tpl, 'no key figure extracted'))
            continue
        hand = conditions(doc, lines, cond)
        vals = {**vals, **hand}
        miss = [k for k in miss if k not in hand]
        out = {}
        for k, x in vals.items():
            # md lines are stored 1-based (an editor's line number, the line a reader jumps to)
            out[k] = {'v': x['v'], 'unit': x['unit'], 'doc': doc, 'page': page_of(pm, x['line']), 'line': x['line'] + 1}
        if any(x['page'] is None for x in out.values()):
            # every value must name its page: a part whose page cannot be derived stays out (BAT54: two headers for 3 pages)
            skipped.append((p['mpn'], tpl, 'page not derivable from the md'))
            continue
        parts[p['id']] = {
            'mpn': p['mpn'], 'family': fam, 'template': tpl, 'doc': doc,
            'pages': pages, 'values': out, 'missing': miss,
        }
    # figures read from a PDF table (encrypted_figures.py) stay, also over a rule's reading of the same part
    if os.path.isfile(a.out):
        with open(a.out, encoding='utf-8') as fh:
            parts.update({i: p for i, p in json.load(fh)['parts'].items() if p['doc'].endswith('.pdf')})
    doc = {
        'version': 1,
        'about': 'Datasheet key figures for encrypted catalog models. Numbers only; each value names its document, its page and its line (1-based, like an editor line number: of the md text, or of the page text for a PDF). A flag stored as 0 because the md gives no such row or statement cites the first line of the md electrical-characteristics section, the table searched for it. Built by tools/model-index/encrypted_facts.py from the read-only datasheet text, and by encrypted_figures.py for a .pdf document.',
        'count': len(parts),
        'parts': parts,
    }
    os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
    with open(a.out, 'w', encoding='utf-8', newline='\n') as fh:
        json.dump(doc, fh, ensure_ascii=False, indent=1)
        fh.write('\n')
    print('facts: %d parts, %d values, skipped %d' % (len(parts), sum(len(p['values']) for p in parts.values()), len(skipped)))
    for s in skipped:
        print('  skipped', s)
    if a.only:
        for pid, p in parts.items():
            print(pid, p['mpn'], {k: v['v'] for k, v in p['values'].items()}, 'missing', p['missing'])

if __name__ == '__main__':
    main()
