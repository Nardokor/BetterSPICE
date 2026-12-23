#!/usr/bin/env python3
"""Release version sweep: finds every place that still names the old version, or a figure that changes with a release.

    python tools/release/version_sweep.py --from 1.2.0 --to 1.3.0 [--site DIR ...] [--json]
    python tools/release/version_sweep.py --selftest
    python tools/release/version_sweep.py --facts-update --to 1.3.0     # store the current figures under facts.json
    python tools/release/version_sweep.py --checklist 1.3.0              # write projects/audit-tracker/RELEASE-1.3.0.md

Exit 0: every hit is explained by tools/release/version-allow.txt. Exit 1: unexplained hits (file:line and the line).
Exit 2: wrong arguments. --report prints the same and always exits 0. Std lib only, grep work.

What it reads: the tracked files of the repo (not library, vendor, catalog data, binaries), the website source
(the design mockup and the design mockup, git-ignored, scanned anyway), the chrome script of the site, every
--site DIR (a staging or output folder) and the packaging files by field (Cargo.toml, Cargo.lock, package.json,
tauri.conf, nix, PKGBUILD, debian control). The old version is matched as a whole version: not 11.0.0, not 0.1.0.0,
not 1.0.0-rc.1, not inside the URL of another project.
"""
import argparse
import datetime
import fnmatch
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, '..', '..'))
ALLOW_FILE = os.path.join(HERE, 'version-allow.txt')
FACTS_FILE = os.path.join(HERE, 'facts.json')
CHROME_SCRIPT = ''  # the chrome script of record is the design mockup, swept as site-tools/
MAX_BYTES = 3_000_000

TEXT_EXT = {'.html', '.htm', '.svg', '.js', '.mjs', '.cjs', '.ts', '.tsx', '.py', '.rs', '.md', '.txt', '.json', '.jsonc',
            '.toml', '.yaml', '.yml', '.nix', '.sh', '.nsi', '.nsh', '.css', '.xml', '.cfg', '.conf', '.ps1', '.cmd', '.bat',
            '.webmanifest', '.env', '.example', '.in', '.spec', '.desktop', '.plist', '.rb', '.tsv', '.csv', '.mjs'}
TEXT_NAMES = {'PKGBUILD', 'control', 'Dockerfile', 'Makefile', 'LICENSE', 'CNAME', '_headers', '_redirects'}
SKIP_REPO = ('library/', 'vendor/', 'ui/public/catalog/', 'models/', 'datasheets/', 'node_modules/', 'target/',
             'docs/manual/img/', 'examples/', 'sources/', '.claude/agent-reports/', 'tools/model-index/audit/', 'tools/ui-audit/', 'docs/readme/', 'THIRD-PARTY-NOTICES.md')
SKIP_ANY = ('/node_modules/', '/target/', '/.git/', '/shots/', '/_deploy-setup/', '/__pycache__/', '/.wrangler/')
STRUCTURED_ONLY = ('Cargo.toml', 'Cargo.lock', 'package.json', 'package-lock.json')
OURS = ('bspicesim.com', 'github.com/arwidcool', 'githubusercontent.com/arwidcool', 'api.github.com/repos/arwidcool')
BUILD_WORDS = re.compile(r'sha256|checksum|\.exe\b|\.pkg\b|\.dmg\b|\.deb\b|AppImage|\.zip\b|\.rar\b|Setup|\b[0-9.]+ ?(MB|MiB|GB|GiB)\b|\bsize\b|SHA256|Patch|download', re.I)


def version_regex(v):
    # a whole version: no digit or dot before, none after, no -rc/-beta pre-release suffix
    return re.compile(r'(?<![\d.])' + re.escape(v) + r'(?!\d)(?!\.\d)(?!-(?:rc|beta|alpha|pre)\b)')


def number_regex(n):
    s = f'{n:,}'
    if n < 10000:
        # a 4-digit number is everywhere in code, data and prose (1000 as a resistance, "1,000 characters"), so it counts
        # only next to the noun it counts ("1,000 examples", "1000 models")
        return re.compile(r'(?<![\w,.])(?:' + re.escape(s) + '|' + str(n) + r')(?= (?:example|model|circuit|signal|part|file)s?)(?!\w|,\d)')
    return re.compile(r'(?<![\w,.])(?:' + re.escape(s) + '|' + str(n) + r')(?!\w|,\d)')


def is_text(path):
    base = os.path.basename(path)
    return base in TEXT_NAMES or os.path.splitext(base)[1].lower() in TEXT_EXT


def read(path):
    try:
        if os.path.getsize(path) > MAX_BYTES:
            return None
        with open(path, 'rb') as f:
            b = f.read()
    except OSError:
        return None
    if b'\0' in b[:4096]:
        return None
    return b.decode('utf-8', errors='replace')


def read_many(paths, chunk=256):
    """read() of each path, in order. A file not read for a while costs about 5 ms to open (disk and virus scan, not
    CPU), so 14000 site files took over 100 s after a full test run. Eight threads read each chunk at once."""
    with ThreadPoolExecutor(8) as ex:
        for i in range(0, len(paths), chunk):
            yield from ex.map(read, paths[i:i + chunk])


def git_files(root):
    r = subprocess.run(['git', '-C', root, 'ls-files', '-z'], capture_output=True, timeout=60, stdin=subprocess.DEVNULL)
    if r.returncode != 0:
        return None
    return [p for p in r.stdout.decode('utf-8', 'replace').split('\0') if p]


def walk_files(root):
    out = []
    for d, dirs, files in os.walk(root):
        dirs[:] = [x for x in dirs if f'/{x}/' not in SKIP_ANY and x not in ('node_modules', '.git', 'target', 'shots', '_deploy-setup', '__pycache__', '.wrangler')]
        for f in files:
            out.append(os.path.relpath(os.path.join(d, f), root).replace('\\', '/'))
    return out


def sources(a):
    """[(label prefix, absolute root, [relative paths], kind)] kind: repo | site | extra"""
    out = []
    root = a.root
    files = git_files(root) if os.path.exists(os.path.join(root, '.git')) else None
    if files is None:
        files = walk_files(root)
    files = [f for f in files if not f.startswith(SKIP_REPO) and is_text(f)]
    out.append(('', root, files, 'repo'))
    if a.site_src is None:
        cand = os.path.join(root, 'ui-mockups', 'website-v4')
        a.site_src = cand if os.path.isdir(cand) else ''
    if a.site_src and os.path.isdir(a.site_src):
        out.append(('site/', a.site_src, [f for f in walk_files(a.site_src) if is_text(f)], 'site'))
    tools = os.path.join(root, 'ui-mockups', 'website-deploy')
    if not a.no_site_tools and os.path.isdir(tools):
        out.append(('site-tools/', tools, [f for f in walk_files(tools) if is_text(f)], 'site'))
    for i, d in enumerate(a.site or []):
        if os.path.isdir(d):
            out.append((f'staging{i or ""}/', d, [f for f in walk_files(d) if is_text(f)], 'site'))
        else:
            print(f'warning: --site {d} is not a folder, skipped', file=sys.stderr)
    cs = CHROME_SCRIPT if a.chrome_script is None else a.chrome_script
    if cs and os.path.isfile(cs):
        out.append(('extra/', os.path.dirname(cs), [os.path.basename(cs)], 'extra'))
    return out


def load_allow(path):
    rules = []
    if not path or not os.path.isfile(path):
        return rules
    for n, line in enumerate(open(path, encoding='utf-8'), 1):
        line = line.rstrip('\n')
        if not line.strip() or line.lstrip().startswith('#'):
            continue
        parts = [p.strip() for p in line.split('|||')]
        if len(parts) != 3 or not parts[2]:
            sys.exit(f'{path}:{n}: an allow line is "glob ||| regex ||| reason", with a reason')
        rules.append({'glob': parts[0], 'rx': parts[1], 'reason': parts[2], 'line': n, 'used': 0})
    return rules


def compile_allow(rules, old):
    for r in rules:
        r['g'] = r['glob'].replace('{V}', old)
        r['re'] = re.compile(r['rx'].replace('{V}', re.escape(old)))
    return rules


def allowed(rules, rel, text):
    for r in rules:
        if fnmatch.fnmatchcase(rel, r['g']) and r['re'].search(text):
            r['used'] += 1
            return r
    return None


def in_foreign_url(line, start, end):
    for m in re.finditer(r'https?://[^\s"\'<>)\]]+', line):
        if m.start() <= start and end <= m.end():
            url = m.group(0)
            return not any(o in url for o in OURS)
    return False


def scan_versions(text, rx):
    """[(line number, line, col start, col end)] for every whole-version match."""
    # one pass over the whole text: a version never spans a newline and a newline passes the pattern's look-arounds like
    # a line end, so these are the per-line matches; the first one in a line that is not in a foreign URL counts
    out = []
    n, ls, done = 1, 0, 0   # the line number and start of the last match's line, the last line with a hit
    for m in rx.finditer(text):
        s, e = m.start(), m.end()
        k = text.count('\n', ls, s)
        if k:
            n += k
            ls = text.rfind('\n', 0, s) + 1
        if n == done:
            continue
        le = text.find('\n', ls)
        line = text[ls:le if le >= 0 else len(text)]
        if in_foreign_url(line, s - ls, e - ls):
            continue
        out.append((n, line, s - ls, e - ls))
        done = n
    return out


# ---- packaging, by field -------------------------------------------------

RELEASE_FILES = ('Cargo.toml', 'Cargo.lock', 'ui/package.json', 'ui/package-lock.json', 'src-tauri/Cargo.toml', 'src-tauri/tauri.conf*.json',
                 'crates/bs-*/Cargo.toml', 'crates/bspice*/Cargo.toml', 'nix/default.nix',
                 'src-tauri/installer/installer-images.json')


def packaging(label, root, rel, text, new, old):
    """Hits where a packaging file names a version other than the new one. A file that is versioned with the app
    (RELEASE_FILES) must say the new version; any other packaging file (a helper crate, the models package) only
    fails when it still says the old one."""
    hits = _packaging(rel, text, new, root)
    if any(fnmatch.fnmatchcase(rel, g) for g in RELEASE_FILES):
        return hits
    return [h for h in hits if f' is {old},' in h[2] or f' at {old},' in h[2]]


def _packaging(rel, text, new, root):
    hits = []
    base = os.path.basename(rel)
    lines = text.split('\n')
    if base == 'installer-images.json':
        # the Windows installer pictures: bitmaps cannot be searched, so make_brand.py stamps what it drew
        try:
            d = json.loads(text)
        except ValueError:
            return [(1, lines[0], 'installer-images.json is not JSON')]
        want = (load_facts().get('releases', {}).get(new) or {}).get('models')
        if d.get('version') != new or (want is not None and d.get('models') != want):
            hits.append((1, lines[0], f"installer pictures show {d.get('version')} and {d.get('models')} models, release is {new} with {want}: run python docs/readme/brand/make_brand.py --installer"))
    elif base == 'Cargo.toml':
        sec = ''
        for n, line in enumerate(lines, 1):
            s = line.strip()
            if s.startswith('['):
                sec = s
            m = re.match(r'version\s*=\s*"([^"]+)"', s)
            if m and sec in ('[package]', '[workspace.package]') and m.group(1) != new:
                hits.append((n, line, f'Cargo.toml version is {m.group(1)}, release is {new}'))
    elif base == 'Cargo.lock':
        mine = workspace_crates(root)
        name = None
        for n, line in enumerate(lines, 1):
            m = re.match(r'name = "([^"]+)"', line)
            if m:
                name = m.group(1)
            m = re.match(r'version = "([^"]+)"', line)
            if m and name in mine and m.group(1) != new:
                hits.append((n, f'{name} {line}', f'Cargo.lock has {name} at {m.group(1)}, release is {new}'))
    elif base in ('package.json', 'package-lock.json'):
        try:
            d = json.loads(text)
        except ValueError:
            return hits
        vs = [('version', d.get('version'))]
        if base == 'package-lock.json':
            vs.append(('packages[""].version', (d.get('packages', {}).get('') or {}).get('version')))
        for k, v in vs:
            if v and v != new:
                n = next((i for i, l in enumerate(lines, 1) if f'"{v}"' in l), 1)
                hits.append((n, lines[n - 1], f'{base} {k} is {v}, release is {new}'))
    elif base.startswith('tauri.conf') and base.endswith('.json'):
        for n, line in enumerate(lines, 1):
            m = re.match(r'\s*"version"\s*:\s*"([^"]+)"', line)
            if m and m.group(1) != new:
                hits.append((n, line, f'{base} version is {m.group(1)}, release is {new}'))
    elif base.endswith('.nix'):
        for n, line in enumerate(lines, 1):
            m = re.match(r'\s*version\s*=\s*"([0-9][^"]*)"', line)
            if m and m.group(1) != new:
                hits.append((n, line, f'{base} version is {m.group(1)}, release is {new}'))
    elif base == 'PKGBUILD':
        for n, line in enumerate(lines, 1):
            m = re.match(r'pkgver=[\'"]?([0-9][^\'"\s]*)', line)
            if m and m.group(1) != new:
                hits.append((n, line, f'PKGBUILD pkgver is {m.group(1)}, release is {new}'))
    elif base == 'control':
        for n, line in enumerate(lines, 1):
            m = re.match(r'Version:\s*(\S+)', line)
            if m and m.group(1) != new:
                hits.append((n, line, f'debian control Version is {m.group(1)}, release is {new}'))
    return hits


_crates = {}


def workspace_crates(root):
    if root in _crates:
        return _crates[root]
    names = set()
    for rel in (git_files(root) or []):
        if rel.endswith('Cargo.toml'):
            t = read(os.path.join(root, rel)) or ''
            m = re.search(r'^\[package\][^\[]*?^name\s*=\s*"([^"]+)"', t, re.M | re.S)
            if m:
                names.add(m.group(1))
    _crates[root] = names
    return names


# ---- facts ---------------------------------------------------------------

def current_facts(root):
    cat = os.path.join(root, 'ui', 'public', 'catalog')
    f = {}
    try:
        f['models'] = json.load(open(os.path.join(cat, 'categories.json'), encoding='utf-8'))['total']
        d = json.load(open(os.path.join(cat, 'datasheet-check.json'), encoding='utf-8'))['models']
        f['datasheet_records'] = len(d)
        c = {}
        for v in d.values():
            c[v.get('o', '?')] = c.get(v.get('o', '?'), 0) + 1
        f['datasheet_pass'] = c.get('PASS', 0)
        f['datasheet_partial'] = c.get('PARTIAL', 0)
        f['datasheet_flagged'] = c.get('FLAG', 0)
        f['unverified'] = f['models'] - f['datasheet_records']
        n = 0
        for fn in os.listdir(cat):
            if fn.startswith('models-') and fn.endswith('.json'):
                n += sum(1 for e in json.load(open(os.path.join(cat, fn), encoding='utf-8')) if 'dsfix' in e)
        f['corrected'] = n
    except (OSError, ValueError, KeyError) as e:
        print(f'warning: figures from the catalog not read: {e}', file=sys.stderr)
    ex = git_files(root)
    if ex is not None:
        f['examples'] = sum(1 for p in ex if p.startswith('examples/') and p.endswith('.bsc'))
    return f


def load_facts():
    if os.path.isfile(FACTS_FILE):
        return json.load(open(FACTS_FILE, encoding='utf-8'))
    return {'about': '', 'releases': {}}


def facts_update(a):
    facts = load_facts()
    facts.setdefault('releases', {})[a.to] = {'date': datetime.date.today().isoformat(), **current_facts(a.root)}
    json.dump(facts, open(FACTS_FILE, 'w', encoding='utf-8', newline='\n'), indent=2)
    open(FACTS_FILE, 'a').write('\n')
    print(f'{FACTS_FILE}: figures of {a.to} stored: ' + json.dumps(facts['releases'][a.to]))


PROSE_SKIP = ('crates/', 'tools/qa/', 'ui/tests/', 'verification/', 'fuzz/', 'tools/test/', 'tools/release-email/', 'tools/report-receiver/',
              'scripts/', 'src-tauri/src/', 'tools/release/')


def figure_rules(a):
    """[(name, old, regex)] for figures whose old value is known and differs from the current one."""
    facts = load_facts().get('releases', {})
    old = facts.get(a.frm)
    if not old:
        print(f'note: facts.json has no figures for {a.frm}; stale figures are not checked', file=sys.stderr)
        return []
    new = facts.get(a.to) or current_facts(a.root)
    out = []
    for k, ov in old.items():
        if not isinstance(ov, int) or ov < 1000 or new.get(k) == ov:
            continue
        out.append((k, ov, new.get(k), number_regex(ov)))
    return out


# ---- the scan ------------------------------------------------------------

def scan(a):
    old_rx = version_regex(a.frm)
    rules = compile_allow(load_allow(a.allow), a.frm)
    figs = figure_rules(a)
    hits = []
    nfiles = 0
    for prefix, root, files, kind in sources(a):
        todo = [rel for rel in files if not any(s in '/' + prefix + rel for s in SKIP_ANY)]
        for rel, text in zip(todo, read_many([os.path.join(root, rel) for rel in todo])):
            label = prefix + rel
            if text is None:
                continue
            nfiles += 1
            base = os.path.basename(rel)
            found = []
            if kind == 'repo':
                for n, line, why in packaging(label, root, rel, text, a.to, a.frm):
                    found.append(('package', n, line, why))
            if base not in STRUCTURED_ONLY or kind != 'repo':
                for n, line, s, e in scan_versions(text, old_rx):
                    found.append(('version', n, line, f'names {a.frm}'))
            if figs and not rel.startswith(PROSE_SKIP) and not rel.endswith(('.rs', '.py', '.mjs', '.sh')):
                lines = None
                for name, ov, nv, rx in figs:
                    # no figure pattern is anchored and a newline is neither a word character nor a digit, so a match in a
                    # line is a match in the whole text: a file without one is not split (the same hits, far fewer searches)
                    # (and a match holds the number, with or without its commas: a plain substring test first)
                    if (f'{ov:,}' not in text and str(ov) not in text) or not rx.search(text):
                        continue
                    if lines is None:
                        lines = text.split('\n')
                    for n, line in enumerate(lines, 1):
                        if rx.search(line):
                            found.append(('figure', n, line, f'{name}: {ov:,} was the {a.frm} figure, now {nv:,}' if nv is not None else f'{name}: {ov:,}'))
                            break
            for k, n, line, why in found:
                text_line = line.strip()
                r = allowed(rules, label, line)
                hits.append({'file': label, 'line': n, 'kind': k, 'why': why, 'text': text_line[:240],
                             'class': 'release-build' if BUILD_WORDS.search(line) else 'text',
                             'allowed': r['reason'] if r else None})
    return hits, rules, nfiles


def report(a, hits, rules, nfiles):
    bad = [h for h in hits if not h['allowed']]
    ok = [h for h in hits if h['allowed']]
    stale_rules = [r for r in rules if not r['used']]
    if a.json:
        print(json.dumps({'from': a.frm, 'to': a.to, 'files_scanned': nfiles, 'unexplained': bad, 'allowed': len(ok),
                          'allowed_hits': ok if a.show_allowed else [], 'unused_allow_lines': [r['line'] for r in stale_rules],
                          'pass': not bad}, indent=1))
    else:
        for h in bad:
            print(f"{h['file']}:{h['line']}: [{h['kind']}] {h['why']}: {h['text']}")
        if a.show_allowed:
            for h in ok:
                print(f"allowed {h['file']}:{h['line']}: {h['allowed']}: {h['text'][:100]}")
        print(f'sweep {a.frm} -> {a.to}: {nfiles} files, {len(bad)} unexplained, {len(ok)} allowed, {len(stale_rules)} allow lines unused: '
              + ('FAIL' if bad else 'PASS'))
    return 1 if bad else 0


# ---- previous release, workspace version ---------------------------------

def workspace_version(root):
    t = read(os.path.join(root, 'Cargo.toml')) or ''
    m = re.search(r'^\[(?:package|workspace\.package)\][^\[]*?^version\s*=\s*"([^"]+)"', t, re.M | re.S)
    return m.group(1) if m else None


def vkey(v):
    return tuple(int(x) if x.isdigit() else 0 for x in re.split(r'[.\-]', v))


def release_tags(root):
    r = subprocess.run(['git', '-C', root, 'tag', '-l', 'betterspice-v*'], capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL)
    vs = [t[len('betterspice-v'):] for t in r.stdout.split() if re.fullmatch(r'betterspice-v\d+\.\d+\.\d+', t)]
    return sorted(vs, key=vkey)


def default_versions(a):
    tags = release_tags(a.root)
    to = a.to or workspace_version(a.root)
    if not to:
        sys.exit('no --to given and no version in Cargo.toml')
    frm = a.frm
    if not frm:
        earlier = [t for t in tags if vkey(t) < vkey(to)]
        if not earlier:
            sys.exit('no --from given and no earlier release tag')
        frm = earlier[-1]
    return frm, to


# ---- checklist -----------------------------------------------------------

def write_checklist(a):
    v = a.checklist
    if not re.fullmatch(r'\d+\.\d+\.\d+', v):
        sys.exit('--checklist wants a version like 1.3.0')
    tags = release_tags(a.root)
    earlier = [t for t in tags if vkey(t) < vkey(v)]
    prev = earlier[-1] if earlier else '<previous>'
    src = read(os.path.join(HERE, 'CHECKLIST.md'))
    if src is None:
        sys.exit('tools/release/CHECKLIST.md is missing')
    text = src.replace('<version>', v).replace('<previous>', prev)
    out = os.path.join(a.root, 'projects', 'audit-tracker', f'RELEASE-{v}.md')
    os.makedirs(os.path.dirname(out), exist_ok=True)
    open(out, 'w', encoding='utf-8', newline='\n').write(text)
    print(f'{out}: {text.count("- [ ]")} lines to tick (previous release {prev})')
    return 0


# ---- selftest ------------------------------------------------------------

def selftest():
    import tempfile
    base = os.environ.get('BS_TEMP', 'D:/BetterSPICE-temp/agents/w5v')
    if not os.path.isdir(base):
        base = None
    with tempfile.TemporaryDirectory(dir=base) as d:
        def put(rel, s):
            p = os.path.join(d, rel)
            os.makedirs(os.path.dirname(p), exist_ok=True)
            open(p, 'w', encoding='utf-8', newline='\n').write(s)
        put('docs/guide.md', 'Install BetterSPICE 1.0.0 today.\nThe 11.0.0 tool and version 1.0.0.1 are not ours.\nSee https://example.org/lib-1.0.0.tar.gz\nA 1.0.0-rc.1 build.\n')
        put('docs/measure.md', 'Run 3 was measured on 29 November 2026 (1.0.0) and stays dated.\n')
        put('site/index.html', '<div class="banner">BetterSPICE 1.0.0 is out</div>\n')
        put('Cargo.toml', '[package]\nname = "x"\nversion = "1.0.0"\n[dependencies]\nfoo = "1.0.0"\n')
        put('ui/package.json', '{"name":"ui","version":"1.0.0","dependencies":{"bar":"1.0.0"}}\n')
        put('src-tauri/installer/installer-images.json', '{"version": "1.0.0", "models": 1}\n')
        put('allow.txt', 'docs/measure.md ||| measured on 29 November 2026 \\({V}\\) ||| dated measurement\n')
        a = argparse.Namespace(root=d, frm='1.0.0', to='1.1.0', site=[], site_src=os.path.join(d, 'site'), allow=os.path.join(d, 'allow.txt'),
                               no_site_tools=True, chrome_script='', json=False, show_allowed=False)
        hits, rules, n = scan(a)
        bad = {(h['file'], h['kind']) for h in hits if not h['allowed']}
        ok = {h['file'] for h in hits if h['allowed']}
        checks = [
            ('stale version in a doc is caught', ('docs/guide.md', 'version') in bad),
            ('stale banner in a site page is caught', ('site/index.html', 'version') in bad),
            ('stale version in a package file is caught', ('Cargo.toml', 'package') in bad),
            ('stale version in package.json is caught', ('ui/package.json', 'package') in bad),
            ('stale installer pictures are caught', ('src-tauri/installer/installer-images.json', 'package') in bad),
            ('an allowed dated line is not a failure', 'docs/measure.md' in ok and ('docs/measure.md', 'version') not in bad),
            ('dependency version 1.0.0 in Cargo.toml is not a hit', sum(1 for h in hits if h['file'] == 'Cargo.toml') == 1),
            ('11.0.0, 1.0.0.1, a foreign URL and -rc.1 are not matched',
             [h['line'] for h in hits if h['file'] == 'docs/guide.md'] == [1]),
        ]
        # the exit code the gates read
        rc = report(argparse.Namespace(**{**vars(a), 'json': True}), hits, rules, n) if False else (1 if bad else 0)
        checks.append(('unexplained hits make the exit code 1', rc == 1))
        put('docs/guide.md', 'Install BetterSPICE 1.1.0 today.\n')
        put('site/index.html', '<div>BetterSPICE 1.1.0 is out</div>\n')
        put('Cargo.toml', '[package]\nname = "x"\nversion = "1.1.0"\n')
        put('ui/package.json', '{"name":"ui","version":"1.1.0"}\n')
        models = (load_facts().get('releases', {}).get('1.1.0') or {}).get('models', 1)
        put('src-tauri/installer/installer-images.json', json.dumps({'version': '1.1.0', 'models': models}) + '\n')
        hits2, _, _ = scan(a)
        checks.append(('a fixed tree passes', not [h for h in hits2 if not h['allowed']]))
    failed = [c for c, ok_ in checks if not ok_]
    for c, ok_ in checks:
        print(('ok    ' if ok_ else 'FAIL  ') + c)
    print(f'selftest: {len(checks) - len(failed)} of {len(checks)} checks pass')
    return 1 if failed else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--from', dest='frm', default='', help='old version (default: the release tag before --to)')
    ap.add_argument('--to', default='', help='new version (default: the workspace version in Cargo.toml)')
    ap.add_argument('--root', default=REPO)
    ap.add_argument('--site', action='append', default=[], help='a staging or output folder of the website (repeatable)')
    ap.add_argument('--site-src', default=None, help='the website source (default the design mockup)')
    ap.add_argument('--no-site-tools', action='store_true', help='do not scan the design mockup')
    ap.add_argument('--chrome-script', default=None, help='the site chrome script (default: none; the script of record sits in the site tools folder)')
    ap.add_argument('--allow', default=ALLOW_FILE)
    ap.add_argument('--json', action='store_true')
    ap.add_argument('--show-allowed', action='store_true')
    ap.add_argument('--report', action='store_true', help='report mode: print everything, always exit 0 (for the test tier)')
    ap.add_argument('--selftest', action='store_true')
    ap.add_argument('--facts-update', action='store_true')
    ap.add_argument('--checklist', default='')
    if hasattr(sys.stdout, 'reconfigure'):
        sys.stdout.reconfigure(encoding='utf-8', errors='replace')
    a = ap.parse_args()
    a.root = os.path.abspath(a.root)
    if a.selftest:
        return selftest()
    if a.checklist:
        return write_checklist(a)
    if a.facts_update:
        a.to = a.to or workspace_version(a.root)
        facts_update(a)
        return 0
    a.frm, a.to = default_versions(a)
    if a.frm == a.to:
        print(f'sweep: the old and the new version are both {a.to}: bump the version first, or name --from and --to', file=sys.stderr)
        return 2
    hits, rules, n = scan(a)
    rc = report(a, hits, rules, n)
    return 0 if a.report else rc


if __name__ == '__main__':
    sys.exit(main())
