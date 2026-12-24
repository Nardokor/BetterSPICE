#!/usr/bin/env python3
"""BetterSPICE tier runner (beta suite, WP5).

    python tools/test/run_tier.py quick            # every commit, under 10 min
    python tools/test/run_tier.py prerelease       # every release, under 2 h
    python tools/test/run_tier.py weekly           # overnight
    options: --jobs N (lane cap, default 4)  --only ID[,ID]  --skip ID[,ID]  --list  --dry-run
             --allow-stale (stale binaries are a warning, not a failure)  --strict-skips (a skipped P0 entry fails the run)
             --no-preflight  --out DIR  --quiet-wait SECONDS (perf: wait for a quiet machine)

Entries come from tools/test/tiers.json merged with tools/test/tiers.d/*.json (one file per work package).
An entry is {id, tier, cmd, cwd, timeout_s, lane, needs, env, parse, p0, est_s, uses, doc}; see tools/test/README.md.
  tier    quick | prerelease | weekly: the lowest tier the entry runs in (tiers are cumulative). "only": [..] overrides.
  --list  one line per entry: the tiers it runs in (from tier/only, resolved as the run resolves membership), lane,
          est_s, uses and needs
  cmd     argv list. Placeholders: {repo} {py} {node} {bspice} {target} {run} {tmp} {id} {harness_exe} {harness_dir}
          {version} (the workspace version) {next_version} (its last number plus one)
  lane    entries of one lane run one after the other, different lanes run in parallel up to --jobs
  needs   preflight requirements: bspice, wasm, harness, ngspice, repo-examples, wsl
  uses    resource tokens. "port1_listener" (the real app on BSPICE_PORT=1) never overlaps "port1_free" (a test that needs
          nothing on port 1); "alone" runs after everything else, one at a time (perf)
  parse   jsonl | cargo | node | verify | exit      how the checks are counted from the output
Output contract of a suite: one JSON line per check {"id","ok","skip","ms","msg"} (parse jsonl) or its exit code.
Skips are counted as skips and never as passes. A step that ran nothing is "skipped", not "pass".
Exit codes: 0 ok, 1 a check failed or timed out, 2 preflight failed, 3 a P0 entry skipped under --strict-skips.
"""
import argparse, collections, concurrent.futures, ctypes, datetime, html, json, os, re, shutil, socket, subprocess
import sys, threading, time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, '..', '..'))
TIERS = ['quick', 'prerelease', 'weekly']
TIER_ALIAS = {'pre-release': 'prerelease', 'pre': 'prerelease', 'week': 'weekly'}
CONFLICTS = {'port1_listener': {'port1_free'}, 'port1_free': {'port1_listener'}}
RUNS_DIR = os.environ.get('BS_TEST_RUNS', 'D:/BetterSPICE-temp/test-runs')


# ---------------------------------------------------------------- helpers
def workspace_version():
    t = open(os.path.join(REPO, 'Cargo.toml'), encoding='utf-8').read()
    m = re.search(r'^version\s*=\s*"([^"]+)"', t, re.M)
    return m.group(1) if m else '?'


def next_version(v):
    """The version after `v` (its last number plus one): the update test builds the app under it."""
    m = re.match(r'^(.*?)(\d+)$', v)
    return f'{m.group(1)}{int(m.group(2)) + 1}' if m else v


def git(*a):
    try:
        return subprocess.run(['git', '-C', REPO, *a], capture_output=True, text=True, timeout=20, stdin=subprocess.DEVNULL).stdout.strip()
    except Exception:
        return ''


def newest_mtime(paths, exts=None):
    best, who = 0.0, ''
    for p in paths:
        if os.path.isfile(p):
            m = os.path.getmtime(p)
            if m > best:
                best, who = m, p
            continue
        for root, dirs, files in os.walk(p):
            dirs[:] = [d for d in dirs if d not in ('target', 'node_modules', '.git', 'pkg')]
            for f in files:
                if exts and not f.endswith(exts):
                    continue
                fp = os.path.join(root, f)
                try:
                    m = os.path.getmtime(fp)
                except OSError:
                    continue
                if m > best:
                    best, who = m, fp
    return best, who


def crate_srcs(names=None):
    base = os.path.join(REPO, 'crates')
    out = []
    for c in sorted(os.listdir(base)):
        if names and c not in names:
            continue
        out.append(os.path.join(base, c, 'src'))
        out.append(os.path.join(base, c, 'Cargo.toml'))
    return [p for p in out if os.path.exists(p)]


def target_dir():
    return os.path.abspath(os.environ.get('CARGO_TARGET_DIR') or os.path.join(REPO, 'target'))


def find_bspice():
    if os.environ.get('BSPICE_BIN'):
        return os.environ['BSPICE_BIN']
    t = target_dir()
    cands = [os.path.join(t, p, 'bspice.exe' if os.name == 'nt' else 'bspice') for p in ('release', 'quick')]
    cands = [c for c in cands if os.path.exists(c)]
    return max(cands, key=os.path.getmtime) if cands else os.path.join(t, 'release', 'bspice.exe')


def pid_alive(pid):
    """True while process `pid` runs. Never os.kill(pid, 0): on Windows that ends the process."""
    if pid <= 0:
        return False
    if os.name == 'nt':
        k = ctypes.windll.kernel32
        h = k.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
        if not h:
            return False
        code = ctypes.c_ulong()
        ok = k.GetExitCodeProcess(h, ctypes.byref(code))
        k.CloseHandle(h)
        return bool(ok) and code.value == 259  # STILL_ACTIVE
    return os.path.exists(f'/proc/{pid}')


def pin_in_use(d):
    """A pinned folder whose run (owner.pid) is still going. A second run on the same target folder (a WSL lane beside a
    weekly run) removed the first run's copy while none of its bspice calls ran, and the first run's later entries found
    no bspice (perf-full: 6 x WinError 2)."""
    try:
        return pid_alive(int(open(os.path.join(d, 'owner.pid')).read().strip()))
    except (OSError, ValueError):
        return False


def pin_bspice(b, stamp, log=print):
    """A copy of the checked bspice for the whole run, at the same depth in the target folder ({target}/pinned/<stamp>/),
    so the exe-relative lookups (repo, examples, ngspice) find what target/quick/bspice.exe finds. cargo-workspace builds
    the same target: `cargo test --workspace` links bspice again (other features) and failed with "failed to remove file
    target/quick/bspice.exe: Access is denied" while verify-examples ran it; had the link gone through, the rest of the run
    would have tested another binary than the one the preflight checked (T1)."""
    if not os.path.isfile(b):
        return b
    root = os.path.join(target_dir(), 'pinned')
    d = os.path.join(root, stamp)
    try:
        os.makedirs(d, exist_ok=True)
        dst = os.path.join(d, os.path.basename(b))
        shutil.copy2(b, dst)
    except OSError as ex:
        log(f'warn   pinned bspice: cannot copy {b} ({ex}): the run uses it in place')
        return b
    with open(os.path.join(d, 'owner.pid'), 'w') as f:
        f.write(str(os.getpid()))
    for old in os.listdir(root):  # earlier runs' copies; one whose run is still going stays
        if old != stamp and not pin_in_use(os.path.join(root, old)):
            shutil.rmtree(os.path.join(root, old), ignore_errors=True)
    log(f'ok     pinned bspice: {dst} (a copy of {b}) for the whole run')
    return dst.replace('\\', '/')


def local_test_path(key):
    """`key = path` of the git-ignored local-tests.txt at the repo root (files on this PC only), '' when absent."""
    try:
        for ln in open(os.path.join(REPO, 'local-tests.txt'), encoding='utf-8'):
            k, sep, v = ln.partition('=')
            if sep and not ln.lstrip().startswith('#') and k.strip() == key:
                return v.strip()
    except OSError:
        pass
    return ''


def models_dir():
    """The vendor model library for Simulate-class runs (verify examples, LV-VS1): BSPICE_MODELS, else local-tests.txt
    bspice_models. A bspice built into target/ has no models folder beside it, so without this the vendor-chip examples
    stop at "model file not found"."""
    return os.environ.get('BSPICE_MODELS') or local_test_path('bspice_models')


def harness_paths():
    d = os.environ.get('BS_HARNESS_DIR', 'D:/BetterSPICE-temp/agents/wp5/harness')
    return os.path.join(d, 'cg-app.exe'), d


def free_ram_gb():
    if os.name == 'nt':
        class MS(ctypes.Structure):
            _fields_ = [('l', ctypes.c_ulong), ('load', ctypes.c_ulong), ('tp', ctypes.c_ulonglong), ('ap', ctypes.c_ulonglong),
                        ('tpf', ctypes.c_ulonglong), ('apf', ctypes.c_ulonglong), ('tv', ctypes.c_ulonglong), ('av', ctypes.c_ulonglong), ('ex', ctypes.c_ulonglong)]
        s = MS(); s.l = ctypes.sizeof(MS)
        ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(s))
        return s.ap / 2**30
    try:
        for ln in open('/proc/meminfo'):
            if ln.startswith('MemAvailable'):
                return int(ln.split()[1]) / 2**20
    except OSError:
        pass
    return 0.0


def cpu_busy_pct(secs=2.0):
    """CPU use over `secs`, 0 to 100."""
    def read():
        if os.name == 'nt':
            a, b, c = (ctypes.c_ulonglong() for _ in range(3))
            ctypes.windll.kernel32.GetSystemTimes(ctypes.byref(a), ctypes.byref(b), ctypes.byref(c))
            return a.value, b.value + c.value  # idle, kernel (includes idle) + user
        v = [int(x) for x in open('/proc/stat').readline().split()[1:]]
        return v[3], sum(v)
    i0, t0 = read(); time.sleep(secs); i1, t1 = read()
    tot = t1 - t0
    return 0.0 if tot <= 0 else max(0.0, min(100.0, 100.0 * (1 - (i1 - i0) / tot)))


def listening(port):
    s = socket.socket()
    s.settimeout(0.5)
    try:
        s.connect(('127.0.0.1', port))
        return True
    except OSError:
        return False
    finally:
        s.close()


def foreign_procs():
    """Names of busy build or simulator processes that are not ours (quiet-machine flag)."""
    if os.name != 'nt':
        return []
    try:
        out = subprocess.run(['tasklist', '/fo', 'csv', '/nh'], capture_output=True, text=True, timeout=15, stdin=subprocess.DEVNULL).stdout
    except Exception:
        return []
    names = collections.Counter(l.split('","')[0].strip('"').lower() for l in out.splitlines() if l)
    return sorted(n for n in names if n in ('cargo.exe', 'rustc.exe', 'link.exe', 'ngspice.exe', 'bspice.exe', 'betterspice.exe', 'cg-app.exe'))


def kill_tree(p):
    try:
        if os.name == 'nt':
            subprocess.run(['taskkill', '/F', '/T', '/PID', str(p.pid)], capture_output=True, timeout=20, stdin=subprocess.DEVNULL)
        else:
            p.kill()
    except Exception:
        pass


# ---------------------------------------------------------------- config
def load_entries(only_file=None):
    if only_file:
        j = json.load(open(only_file, encoding='utf-8'))
        return {}, j['entries'] if isinstance(j, dict) else j
    base = json.load(open(os.path.join(HERE, 'tiers.json'), encoding='utf-8'))
    entries = list(base.get('entries', []))
    d = os.path.join(HERE, 'tiers.d')
    if os.path.isdir(d):
        for f in sorted(os.listdir(d)):
            if f.endswith('.json'):
                j = json.load(open(os.path.join(d, f), encoding='utf-8'))
                for e in (j['entries'] if isinstance(j, dict) else j):
                    e['_src'] = f
                    entries.append(e)
    ids = collections.Counter(e['id'] for e in entries)
    dup = [i for i, n in ids.items() if n > 1]
    if dup:
        raise SystemExit(f'run_tier: duplicate entry ids: {dup}')
    return base, entries


def entry_tiers(e):
    """The tiers the entry runs in: `only` names them exactly, otherwise `tier` and every later tier (tiers are
    cumulative). The run's membership test and `--list` both read this, so the printed tiers are what the run does."""
    if 'only' in e:
        return [t for t in TIERS if t in e['only']]
    return TIERS[TIERS.index(e.get('tier', 'quick')):]


def entry_in_tier(e, tier):
    return tier in entry_tiers(e)


def subst(v, ctx):
    if isinstance(v, str):
        for k, x in ctx.items():
            v = v.replace('{' + k + '}', str(x))
        return v
    if isinstance(v, list):
        return [subst(x, ctx) for x in v]
    if isinstance(v, dict):
        return {k: subst(x, ctx) for k, x in v.items()}
    return v


# ---------------------------------------------------------------- parsers
# Early returns in a cargo test log: "<reason>: skipped" (D22), "BS-SKIP: <reason>", and the loud-skip helper's
# "SKIPPED (set BS_REQUIRE_ALL=1 to make this a failure): <reason>". `cargo test -- --nocapture` prints libtest's
# "test <name> ... " in front of the first line of a test's output, so the alternatives accept that prefix; a line
# without one belongs to the test whose prefix was last seen.
HELPER_MARK = 'SKIPPED (set BS_REQUIRE_ALL=1 to make this a failure): '
SKIP_LINE = re.compile(
    r'^(?:test (\S+) \.\.\. )?'
    r'(?:([^\n]{3,200}?[:;] skipped\.?)'
    r'|BS-SKIP: ([^\n]*)'
    r'|' + re.escape(HELPER_MARK) + r'([^\n]*))\s*$'
)
LIBTEST_PREFIX = re.compile(r'^test (\S+) \.\.\. ')


def cargo_skips(text):
    """[(test name or '', reason)] for every early-return line of a cargo test log.

    libtest's `test <name> ... ` prefix is kept: one test that prints several helper lines (loopgain_ref, packed.rs)
    counts once, because the lines after its prefixed line are attributed to the same name.
    """
    out, current = [], ''
    for ln in text.splitlines():
        m = LIBTEST_PREFIX.match(ln)
        if m:
            current = m.group(1)
        s = SKIP_LINE.match(ln)
        if s:
            name = s.group(1) or current
            reason = (s.group(2) or s.group(3) or s.group(4) or '').strip()
            if reason:
                out.append((name, reason))
    return out


def parse_output(kind, text, rc):
    """-> dict(pass, fail, skip, fails=[(id,msg)], skips=[(id,msg)], slow=[(ms,id)])"""
    r = {'pass': 0, 'fail': 0, 'skip': 0, 'fails': [], 'skips': [], 'slow': []}
    if kind == 'jsonl':
        for ln in text.splitlines():
            ln = ln.strip()
            if not ln.startswith('{'):
                continue
            try:
                j = json.loads(ln)
            except ValueError:
                continue
            if 'id' not in j or ('ok' not in j and not j.get('skip')):
                continue
            if j.get('skip'):
                r['skip'] += 1; r['skips'].append((j['id'], j.get('msg', '')))
            elif j.get('ok'):
                r['pass'] += 1
            else:
                r['fail'] += 1; r['fails'].append((j['id'], j.get('msg', '')))
            try:  # a check's time is optional: "ms": null or a word must not stop the counting
                r['slow'].append((float(j['ms']), str(j['id'])))
            except (KeyError, TypeError, ValueError):
                pass
    elif kind == 'cargo':
        for m in re.finditer(r'test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored', text):
            r['pass'] += int(m.group(2)); r['fail'] += int(m.group(3)); r['skip'] += int(m.group(4))
        for m in re.finditer(r'^test (\S+) \.\.\. FAILED', text, re.M):
            r['fails'].append((m.group(1), 'FAILED'))
        # tests that return early print "<reason>: skipped", "BS-SKIP: ..." or the helper's SKIPPED line (cargo_tests.py
        # runs with --nocapture); each such test passed with nothing run, so it moves from pass to skip (D22). At most
        # one pass per test name: loopgain_ref prints one helper line per missing vendor example.
        skips = cargo_skips(text)
        names = list(dict.fromkeys(name for name, _ in skips if name))
        unnamed = list(dict.fromkeys(reason for name, reason in skips if not name))
        n = min(len(names) + len(unnamed), r['pass'])
        r['pass'] -= n; r['skip'] += n
        r['skips'] += [('skip', x) for x in dict.fromkeys(reason for _, reason in skips)]
    elif kind == 'node':
        def num(k):
            m = re.findall(r'^[ℹ#]\s*' + k + r'\s+(\d+)', text, re.M)
            return int(m[-1]) if m else 0
        r['pass'], r['fail'] = num('pass'), num('fail')
        r['skip'] = num('skipped') + num('todo') + num('cancelled')
        for m in re.finditer(r'^\s*✖ (.+?) \(([\d.]+)ms\)', text, re.M):
            r['fails'].append((m.group(1), 'FAILED'))
        for m in re.finditer(r'^not ok \d+ - (.+)$', text, re.M):  # TAP, node 22 on Linux
            r['fails'].append((m.group(1), 'FAILED'))
    elif kind == 'verify':
        m = re.findall(r'(\d+) / (\d+) circuits', text)
        if m:
            p, t = int(m[-1][0]), int(m[-1][1])
            r['pass'], r['fail'] = p, t - p
            for ln in text.splitlines():
                if re.search(r'\bFAIL\b', ln) and not ln.startswith('verify '):
                    r['fails'].append((ln.split()[0], ln.strip()[:160]))
        # a circuit verify did not compare (SKIP row: no sidecar, parts not exported, nothing compared) or measured only as
        # approximate (APPROX row: a vendor model against its stand-in) is neither a pass nor a fail: before, it was not
        # counted at all, so a suite with a skipped circuit read "N pass, 0 skipped" (HO1)
        for ln in text.splitlines():
            s = ln.rstrip()
            if ln.startswith('verify ') or not s:
                continue
            if s.endswith('  SKIP') or re.search(r'\s{2}APPROX ±[\d.]+ %$', s):
                r['skip'] += 1
                r['skips'].append((s.split()[0], ' '.join(s.split())[:160]))
    elif kind == 'verify-approx':
        # `bspice verify-approx`: "35 / 42 fixtures measured, 7 skipped (reference not on this PC), 0 failed". A fixture
        # whose reference is not on this PC is a skip: with `parse: exit` the step was one pass and its 7 skips were not
        # counted at all (HO10). The device lines name what was skipped or failed.
        m = re.findall(r'^(\d+) / (\d+) fixtures measured, (\d+) skipped[^,\n]*, (\d+) failed', text, re.M)
        if m:
            meas, _total, sk, fl = (int(x) for x in m[-1])
            r['pass'], r['skip'], r['fail'] = meas, sk, fl
        elif rc != 0:
            r['fail'] = 1
        for ln in text.splitlines():
            dm = re.match(r'^(\S+): (.*)$', ln.strip())
            if not dm:
                continue
            dev, rest = dm.group(1), dm.group(2)
            if 'SKIP' in rest:
                r['skips'].append((dev, rest[:160]))
            if 'FAIL' in rest:
                r['fails'].append((dev, rest[:160]))
        if re.search(r'^FAIL: no fixture was measured', text, re.M):
            r['fails'].append(('verify-approx', 'no fixture was measured'))
            r['fail'] = max(r['fail'], 1)
    else:  # exit
        # a step that returned early prints "<reason>: skipped" (or BS-SKIP: <reason>, or a helper line) and exits 0:
        # a skip, never a pass (D22). Before, update-local and linux-smoke without their inputs read "1 pass" (T1)
        sk = [reason for _, reason in cargo_skips(text)] if rc == 0 else []
        if sk:
            r['skip'] = 1; r['skips'] = [('skip', x) for x in dict.fromkeys(sk)]
        elif rc == 0:
            r['pass'] = 1
        else:
            r['fail'] = 1; r['fails'].append(('exit', f'exit code {rc}'))
    return r


# ---------------------------------------------------------------- preflight
def preflight(tier, entries, ctx, args):
    needs = set()
    for e in entries:
        needs.update(e.get('needs', []))
    checks = []

    def add(name, ok, msg, hard=True):
        checks.append({'name': name, 'ok': bool(ok), 'msg': msg, 'hard': hard})
    ver = workspace_version()
    srcs = crate_srcs()
    newest, who = newest_mtime(srcs, ('.rs', '.toml'))
    # binaries fresh
    if 'bspice' in needs:
        b = ctx['bspice']
        if not os.path.exists(b):
            add('bspice', False, f'{b} does not exist: build it (cargo build --profile quick -p bs-cli --bin bspice)')
        else:
            try:
                v = subprocess.run([b, '--version'], capture_output=True, text=True, timeout=20, stdin=subprocess.DEVNULL,
                                   env=dict(os.environ, BSPICE_PORT='1')).stdout.strip()
            except Exception as ex:
                v = f'unreadable ({ex})'
            m = re.search(r'bspice (\S+)', v)
            vok = bool(m) and m.group(1) == ver
            mt = os.path.getmtime(b)
            fresh = mt >= newest
            add('bspice', vok and fresh,
                f'{b}: reports "{v}" (repo {ver}); built {time.strftime("%m-%d %H:%M", time.localtime(mt))}, newest source {os.path.relpath(who, REPO)} '
                f'{time.strftime("%m-%d %H:%M", time.localtime(newest))}' + ('' if vok and fresh else ' -> STALE'))
    if 'wasm' in needs:
        pkg = os.path.join(REPO, 'ui', 'src', 'engine', 'wasm', 'pkg', 'bs_wasm_bg.wasm')
        n2, w2 = newest_mtime(crate_srcs({'bs-engine', 'bs-wasm', 'bs-parts', 'bs-import'}), ('.rs', '.toml'))
        if not os.path.exists(pkg):
            add('wasm', False, 'ui/src/engine/wasm/pkg/bs_wasm_bg.wasm is missing: run scripts/build-wasm.ps1')
        else:
            mt = os.path.getmtime(pkg)
            add('wasm', mt >= n2, f'WASM pkg built {time.strftime("%m-%d %H:%M", time.localtime(mt))}, newest engine source {os.path.relpath(w2, REPO)} '
                f'{time.strftime("%m-%d %H:%M", time.localtime(n2))}' + ('' if mt >= n2 else ' -> STALE (the UI tests would run an old engine)'))
    if 'harness' in needs:
        ex, d = harness_paths()
        if not os.path.exists(ex):
            add('harness', False, f'{ex} does not exist: build it with tools/test/harness.sh (own identifier)')
        else:
            n3, w3 = newest_mtime(crate_srcs() + [os.path.join(REPO, 'src-tauri', 'src'), os.path.join(REPO, 'ui', 'src')], ('.rs', '.toml', '.ts', '.tsx', '.js', '.css'))
            mt = os.path.getmtime(ex)
            side = ex + '.commit'
            sc = open(side).read().strip() if os.path.exists(side) else ''
            head = git('rev-parse', 'HEAD')
            ok = mt >= n3  # the commit in the sidecar is shown, the source times decide
            add('harness', ok, f'harness exe built {time.strftime("%m-%d %H:%M", time.localtime(mt))}, newest source {os.path.relpath(w3, REPO)} '
                f'{time.strftime("%m-%d %H:%M", time.localtime(n3))}' + (f', built at {sc[:9]} (HEAD {head[:9]})' if sc else '') + ('' if ok else ' -> STALE'))
    if 'ngspice' in needs:
        add('ngspice', os.path.exists(os.path.join(REPO, 'vendor', 'ngspice')) or bool(shutil.which('ngspice')),
            'ngspice library present (vendor/ngspice)', hard=False)
    # resources
    need_ram = getattr(args, 'min_ram', 0) or {'quick': 6, 'prerelease': 8, 'weekly': 12}[tier]
    ram = free_ram_gb()
    add('free-ram', ram >= need_ram, f'{ram:.1f} GB free, need {need_ram} GB')
    tmpd = os.path.abspath(RUNS_DIR)
    os.makedirs(tmpd, exist_ok=True)
    need_disk = {'quick': 20, 'prerelease': 40, 'weekly': 60}[tier]
    free = shutil.disk_usage(tmpd).free / 2**30
    add('free-disk', free >= need_disk, f'{free:.0f} GB free on {os.path.splitdrive(tmpd)[0] or "/"}, need {need_disk} GB')
    if any('port1_free' in e.get('uses', []) for e in entries) or True:
        l1 = listening(1)
        add('port-1', not l1, 'nothing listens on 127.0.0.1:1' if not l1 else 'something listens on 127.0.0.1:1 (a real-exe app or a leftover): CLI tests that expect "nothing listens" would fail')
    md = ctx.get('models', '')
    if any('{models}' in json.dumps(e.get('env', {})) for e in entries):
        okm = bool(md) and os.path.isdir(md)
        add('models', okm, (f'vendor model library {md} (BSPICE_MODELS or local-tests.txt bspice_models), passed as BSPICE_MODELS to the entries that ask for {{models}}' if okm else
                            f'no vendor model library ({md or "set BSPICE_MODELS or bspice_models in local-tests.txt"}): verify examples reports the vendor-chip examples as "model file not found"'), hard=False)
    add('owner-app', True, 'owner app port 47800 ' + ('is listening: the runner never uses it, children get BSPICE_PORT=1 or their own port' if listening(47800) else 'is quiet'), hard=False)
    if 'wsl' in needs:
        ok = bool(shutil.which('wsl'))
        add('wsl', ok, 'wsl.exe found' if ok else 'wsl.exe missing', hard=False)
    ok_all = True
    for c in checks:
        if not c['ok'] and c['hard']:
            ok_all = False
            if args.allow_stale and c['name'] in ('bspice', 'wasm', 'harness'):
                c['msg'] += ' (allowed by --allow-stale)'; ok_all = ok_all
                c['allowed'] = True
    ok_all = all(c['ok'] or not c['hard'] or c.get('allowed') for c in checks)
    return ok_all, checks


# ---------------------------------------------------------------- run one entry
def run_entry(e, ctx, run_dir, tier):
    res = {'id': e['id'], 'lane': e.get('lane', e['id']), 'p0': e.get('p0', True), 'doc': e.get('doc', ''), 'est_s': e.get('est_s'),
           'status': 'error', 'pass': 0, 'fail': 0, 'skip': 0, 'fails': [], 'skips': [], 'slow': [], 'ms': 0, 'rc': None, 'log': ''}
    logp = os.path.join(run_dir, 'logs', re.sub(r'[^\w.-]', '_', e['id']) + '.log')
    res['log'] = os.path.relpath(logp, run_dir).replace('\\', '/')
    tmp = os.path.join(run_dir, 'tmp', re.sub(r'[^\w.-]', '_', e['id']))
    os.makedirs(tmp, exist_ok=True)
    skiplog = os.path.join(tmp, 'skips.txt')
    c = dict(ctx, id=e['id'], tmp=tmp, skiplog=skiplog)
    cmd = subst(e['cmd'], c)
    cwd = subst(e.get('cwd', '{repo}'), c)
    env = dict(os.environ)
    env.update({'BSPICE_PORT': '1', 'PYTHONIOENCODING': 'utf-8', 'TMP': tmp, 'TEMP': tmp, 'TMPDIR': tmp, 'BS_SKIP_LOG': skiplog,
                'BS_TEST_RUN_DIR': run_dir, 'BS_TEST_TIER': tier,
                'BSPICE_BIN': ctx['bspice'], 'BSPICE': ctx['bspice'], 'BSPICE_EXE': ctx['bspice']})  # the fresh binary the preflight checked (D23)
    env.setdefault('BSPICE_PSPICE', 'off')  # PSpice is never started, unless BSPICE_PSPICE names it
    env['BS_REQUIRE_ALL'] = os.environ.get('BS_REQUIRE_ALL', '1')  # item 1.2: in every tier a skip is a failure (set BS_REQUIRE_ALL=0 to look at a run with skips)
    # ngspice is loaded from BSPICE_NGSPICE, next to the program, or a checkout's vendor/ngspice/bin for a program in that
    # checkout's own target folder: a bspice or quick-profile test built into a CARGO_TARGET_DIR outside the repo is
    # given the repo's copy here
    ngs = os.path.join(REPO, 'vendor', 'ngspice', 'bin')
    if 'BSPICE_NGSPICE' not in env and os.path.isdir(ngs):
        env['BSPICE_NGSPICE'] = ngs
    # cargo entries find the vendor model library (bs-verify's KiCad-Spice-Library tests, accurate_converge) the way the
    # entries that ask for {models} do; the path comes from BSPICE_MODELS or the git-ignored local-tests.txt
    if e.get('lane') == 'cargo' and 'BSPICE_MODELS' not in env and ctx.get('models') and os.path.isdir(ctx['models']):
        env['BSPICE_MODELS'] = ctx['models']
    # the Faust tests find the official compiler and faustprobe by BSPICE_FAUST and BSPICE_FAUSTPROBE; when they are not set,
    # the newest install under D:/Tools/faust (or BS_FAUST_ROOT) is used, without touching the system PATH (tools/faust/README.md)
    froot = os.environ.get('BS_FAUST_ROOT', 'D:/Tools/faust')
    if os.path.isdir(froot):
        vers = sorted((d for d in os.listdir(froot) if os.path.isfile(os.path.join(froot, d, 'bin', 'faust.exe'))), key=lambda v: [int(x) if x.isdigit() else 0 for x in re.split(r'[.-]', v)])
        if vers and 'BSPICE_FAUST' not in env:
            env['BSPICE_FAUST'] = os.path.join(froot, vers[-1], 'bin')
        probe = os.path.join(froot, 'probe', 'faustprobe.exe')
        if os.path.isfile(probe) and 'BSPICE_FAUSTPROBE' not in env:
            env['BSPICE_FAUSTPROBE'] = probe
    env.update({k: subst(v, c) for k, v in e.get('env', {}).items()})
    for k in e.get('unset_env', []):
        env.pop(k, None)
    res['cmd'] = cmd
    t0 = time.time()
    res['t_start'] = round(t0, 3)
    to = e.get('timeout_s', 600)
    try:
        with open(logp, 'w', encoding='utf-8', errors='replace') as lf:
            lf.write('$ ' + ' '.join(cmd) + '\n')
            lf.flush()
            p = subprocess.Popen(cmd, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            out = []

            def pump():
                for b in iter(p.stdout.readline, b''):
                    s = b.decode('utf-8', 'replace')
                    out.append(s); lf.write(s)
            th = threading.Thread(target=pump, daemon=True); th.start()
            try:
                p.wait(timeout=to)
                res['rc'] = p.returncode
            except subprocess.TimeoutExpired:
                kill_tree(p); res['rc'] = None; res['status'] = 'timeout'
                lf.write(f'\n[run_tier] TIMEOUT after {to} s, process tree killed\n')
            th.join(timeout=10)
        text = ''.join(out)
    except OSError as ex:  # a missing program or folder, a file that is not a program, a cwd that is a file
        res['status'] = 'error'; res['fails'] = [('start', f'cannot start: {ex}')]; res['fail'] = 1
        res['ms'] = int((time.time() - t0) * 1000)
        return res
    res['ms'] = int((time.time() - t0) * 1000)
    parsed = parse_output(e.get('parse', 'exit'), text, res['rc'] if res['rc'] is not None else -1)
    res.update({k: parsed[k] for k in ('pass', 'fail', 'skip', 'fails', 'skips', 'slow')})
    if os.path.exists(skiplog):  # tests that returned early report here (D22)
        for ln in open(skiplog, encoding='utf-8', errors='replace').read().splitlines():
            if ln.strip():
                res['skips'].append(('skip', ln.strip())); res['skip'] += 1
                # the test framework counted the early return as a pass: it moves to skip, as the cargo parser's (HO1)
                if res['pass'] > 0:
                    res['pass'] -= 1
    res['slow'] = sorted(res['slow'], reverse=True)[:10]
    if res['status'] != 'timeout':
        if res['rc'] != 0 and res['fail'] == 0:
            res['fail'] = 1; res['fails'].append(('exit', f'exit code {res["rc"]}'))
        ran = res['pass'] + res['fail']
        if res['fail'] > 0 or res['rc'] != 0:
            res['status'] = 'fail'
        elif ran == 0:
            res['status'] = 'skipped'
            res['fails'] = []
            res['skips'].append(('nothing-ran', 'the command exited 0 but no check ran: counted as skipped, not as passed'))
        else:
            res['status'] = 'pass'
    else:
        res['fail'] = max(1, res['fail']); res['fails'] = [('timeout', f'no result after {to} s')] + [f for f in res['fails'] if f[0] != 'exit']
    res['fails'] = list(dict.fromkeys((a, b) for a, b in res['fails']))[:60]
    res['skips'] = res['skips'][:60]
    return res


def run_entry_safe(e, ctx, run_dir, tier):
    """run_entry, and an error of the runner itself (an output it cannot read, a placeholder it cannot fill) is the step's
    error: before, the exception ended the worker thread without a result, its lane stayed "running" and the tier waited
    for ever (HO1)."""
    try:
        return run_entry(e, ctx, run_dir, tier)
    except Exception as ex:
        return {'id': e['id'], 'lane': e.get('lane', e['id']), 'p0': e.get('p0', True), 'doc': e.get('doc', ''), 'est_s': e.get('est_s'),
                'status': 'error', 'pass': 0, 'fail': 1, 'skip': 0, 'fails': [('runner', f'the runner failed on this step: {type(ex).__name__}: {ex}')],
                'skips': [], 'slow': [], 'ms': 0, 'rc': None, 'log': ''}


# ---------------------------------------------------------------- scheduler
def schedule(entries, ctx, run_dir, tier, cap, log):
    normal = [e for e in entries if 'alone' not in e.get('uses', [])]
    alone = [e for e in entries if 'alone' in e.get('uses', [])]
    results = {}
    lanes = collections.OrderedDict()
    for e in normal:
        lanes.setdefault(e.get('lane', e['id']), []).append(e)
    # long lanes first
    order = sorted(lanes, key=lambda k: -sum(x.get('est_s', 60) for x in lanes[k]))
    cv = threading.Condition()
    running = {}  # lane -> entry

    def worker(e):
        log(f'start  {e["id"]}')
        r = run_entry_safe(e, ctx, run_dir, tier)
        with cv:
            results[e['id']] = r
            running.pop(r['lane'] if r['lane'] in running else e.get('lane', e['id']), None)
            cv.notify_all()
        log(f'{r["status"].upper():8s}{e["id"]}  {r["pass"]} pass {r["fail"]} fail {r["skip"]} skip  {r["ms"] / 1000:.1f}s')
    ex = concurrent.futures.ThreadPoolExecutor(max_workers=max(1, cap))
    with cv:
        while any(lanes.values()) or running:
            started = False
            for ln in order:
                q = lanes[ln]
                if not q or ln in running or len(running) >= cap:
                    continue
                e = q[0]
                uses = set(e.get('uses', []))
                bad = any(CONFLICTS.get(u, set()) & set(x for r in running.values() for x in r.get('uses', [])) for u in uses)
                if bad:
                    continue
                q.pop(0); running[ln] = e
                ex.submit(worker, e); started = True
            if not started:
                cv.wait(timeout=1.0)
    ex.shutdown(wait=True)
    for e in alone:  # perf and other timing-sensitive steps, one at a time, on their own
        log(f'start  {e["id"]} (alone)')
        r = run_entry_safe(e, ctx, run_dir, tier)
        results[e['id']] = r
        log(f'{r["status"].upper():8s}{e["id"]}  {r["pass"]} pass {r["fail"]} fail {r["skip"]} skip  {r["ms"] / 1000:.1f}s')
    return results


# ---------------------------------------------------------------- report
def write_report(run_dir, rep):
    json.dump(rep, open(os.path.join(run_dir, 'report.json'), 'w', encoding='utf-8'), indent=1, ensure_ascii=False)
    col = {'pass': '#1b7f3b', 'fail': '#c0261d', 'timeout': '#c0261d', 'error': '#c0261d', 'skipped': '#a56a00'}
    rows = []
    for r in rep['entries']:
        c = col.get(r['status'], '#444')
        det = ''
        if r['fails']:
            det += '<br>'.join(f'<b>{html.escape(str(a))}</b> {html.escape(str(b))[:200]}' for a, b in r['fails'][:12])
        if r['skips']:
            det += ('<br>' if det else '') + '<span style="color:#a56a00">' + '<br>'.join(f'skip {html.escape(str(a))} {html.escape(str(b))[:200]}' for a, b in r['skips'][:6]) + '</span>'
        rows.append(f'<tr><td>{html.escape(r["id"])}{"" if r["p0"] else " (P1)"}</td><td style="color:{c};font-weight:600">{r["status"].upper()}</td>'
                    f'<td>{r["pass"]}</td><td>{r["fail"]}</td><td>{r["skip"]}</td><td>{r["ms"] / 1000:.1f}</td>'
                    f'<td><a href="{r["log"]}">log</a></td><td>{det}</td></tr>')
    pf = ''.join(f'<li style="color:{"#1b7f3b" if c["ok"] else ("#c0261d" if c["hard"] else "#a56a00")}">{html.escape(c["name"])}: {html.escape(c["msg"])}</li>' for c in rep['preflight']['checks'])
    s = rep['summary']
    page = f'''<!doctype html><meta charset="utf-8"><title>{rep["tier"]} {rep["stamp"]}</title>
<style>body{{font:14px system-ui,sans-serif;margin:24px;color:#222}}table{{border-collapse:collapse}}td,th{{border:1px solid #ccc;padding:4px 8px;vertical-align:top;text-align:left}}
th{{background:#f0f0f0}}h1{{font-size:20px}}</style>
<h1>BetterSPICE {html.escape(rep["tier"])} tier: <span style="color:{"#1b7f3b" if s["verdict"] == "PASS" else "#c0261d"}">{s["verdict"]}</span></h1>
<p>{html.escape(rep["stamp"])}, commit {html.escape(rep["commit"][:9])}{" (dirty tree)" if rep["dirty"] else ""}, version {html.escape(rep["version"])}, wall {rep["wall_s"]:.0f} s,
{s["pass"]} pass, {s["fail"]} fail, <b>{s["skip"]} skipped</b> in {len(rep["entries"])} steps ({s["steps_skipped"]} steps skipped entirely). Quiet machine at start: {rep["quiet"]["quiet"]} ({html.escape(rep["quiet"]["why"])}).</p>
<h3>Preflight {"passed" if rep["preflight"]["ok"] else "FAILED"}</h3><ul>{pf}</ul>
<table><tr><th>step</th><th>result</th><th>pass</th><th>fail</th><th>skip</th><th>s</th><th>log</th><th>failing checks and skips</th></tr>{"".join(rows)}</table>'''
    open(os.path.join(run_dir, 'report.html'), 'w', encoding='utf-8').write(page)


def quiet_flag(sample=3.0):
    cpu = cpu_busy_pct(sample)
    procs = foreign_procs()
    ram = free_ram_gb()
    bad = []
    if cpu >= 25:
        bad.append(f'cpu {cpu:.0f} %')
    if procs:
        bad.append('processes ' + ','.join(procs))
    if ram < 8:
        bad.append(f'free ram {ram:.1f} GB')
    return {'quiet': not bad, 'cpu_pct': round(cpu, 1), 'procs': procs, 'free_ram_gb': round(ram, 1), 'why': 'ok' if not bad else '; '.join(bad)}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('tier')
    ap.add_argument('--jobs', type=int, default=4)
    ap.add_argument('--only', default='')
    ap.add_argument('--skip', default='')
    ap.add_argument('--list', action='store_true')
    ap.add_argument('--dry-run', action='store_true')
    ap.add_argument('--allow-stale', action='store_true')
    ap.add_argument('--min-ram', type=float, default=0, help='free RAM the preflight asks for, in GB (default by tier: 6, 8, 12); lower it with fewer --jobs')
    ap.add_argument('--strict-skips', action='store_true')
    ap.add_argument('--no-preflight', action='store_true')
    ap.add_argument('--out', default=RUNS_DIR)
    ap.add_argument('--entries', default='', help='use only the entries of this JSON file (the selftest does)')
    ap.add_argument('--preflight-only', action='store_true')
    ap.add_argument('--quiet-wait', type=int, default=0)
    args = ap.parse_args()
    tier = TIER_ALIAS.get(args.tier, args.tier)
    if tier not in TIERS:
        raise SystemExit(f'unknown tier {args.tier}')
    base, allv = load_entries(a_entries) if (a_entries := next((sys.argv[i + 1] for i, x in enumerate(sys.argv) if x == '--entries' and i + 1 < len(sys.argv)), '')) else load_entries()
    entries = [e for e in allv if entry_in_tier(e, tier)]
    only = [x for x in args.only.split(',') if x]
    skip = [x for x in args.skip.split(',') if x]
    if only:
        entries = [e for e in entries if e['id'] in only or any(e['id'].startswith(o.rstrip('*')) for o in only if o.endswith('*'))]
        missing = [o for o in only if not o.endswith('*') and o not in [e['id'] for e in allv]]
        if missing:
            raise SystemExit(f'unknown entry ids: {missing}')
    entries = [e for e in entries if e['id'] not in skip]
    if args.list:
        for e in entries:
            t = 'tiers=' + ','.join(entry_tiers(e))
            print(f'{e["id"]:34s} {t:29s} lane={e.get("lane", e["id"]):10s} est={e.get("est_s", "?"):>5} uses={e.get("uses", [])} needs={e.get("needs", [])}')
        print(len(entries), 'entries in', tier)
        return 0
    stamp = datetime.datetime.now().strftime('%Y%m%d-%H%M%S')
    run_dir = os.path.join(args.out, f'{tier}-{stamp}')
    os.makedirs(os.path.join(run_dir, 'logs'), exist_ok=True)
    hx, hd = harness_paths()
    ctx = {'repo': REPO.replace('\\', '/'), 'py': sys.executable, 'node': shutil.which('node') or 'node', 'bspice': find_bspice().replace('\\', '/'),
           'target': target_dir().replace('\\', '/'), 'run': run_dir.replace('\\', '/'), 'harness_exe': hx.replace('\\', '/'), 'harness_dir': hd.replace('\\', '/'),
           'tier': tier, 'models': models_dir().replace('\\', '/'), 'version': workspace_version(), 'next_version': next_version(workspace_version())}
    lf = open(os.path.join(run_dir, 'run.log'), 'w', encoding='utf-8')
    t00 = time.time()

    def log(m):
        s = f'[{time.time() - t00:6.0f}s] {m}'
        print(s, flush=True); lf.write(s + '\n'); lf.flush()
    log(f'{tier} tier, {len(entries)} entries, run dir {run_dir}')
    if args.dry_run:
        for e in entries:
            print(' '.join(subst(e['cmd'], dict(ctx, id=e['id'], tmp='<tmp>', skiplog='<skiplog>'))))
        return 0
    if args.quiet_wait and any('alone' in e.get('uses', []) for e in entries):
        end = time.time() + args.quiet_wait
        while time.time() < end and not quiet_flag(3)['quiet']:
            log('waiting for a quiet machine'); time.sleep(20)
    quiet = quiet_flag(2)
    if args.no_preflight:
        pf_ok, checks = True, [{'name': 'preflight', 'ok': True, 'msg': 'skipped by --no-preflight', 'hard': False}]
    else:
        pf_ok, checks = preflight(tier, entries, ctx, args)
    for c in checks:
        log(('ok     ' if c['ok'] else ('FAILED ' if c['hard'] else 'warn   ')) + f'{c["name"]}: {c["msg"]}')
    if args.preflight_only:
        return 0 if pf_ok else 2
    rep = {'tier': tier, 'stamp': stamp, 'commit': git('rev-parse', 'HEAD'), 'dirty': bool(git('status', '--porcelain', '--', 'crates', 'ui/src', 'src-tauri', 'tools')),
           'version': workspace_version(), 'quiet': quiet, 'preflight': {'ok': pf_ok, 'checks': checks}, 'entries': [], 'wall_s': 0,
           'summary': {}, 'args': vars(args)}
    if not pf_ok:
        rep['summary'] = {'verdict': 'PREFLIGHT FAILED', 'pass': 0, 'fail': 0, 'skip': 0, 'steps_skipped': 0}
        rep['wall_s'] = time.time() - t00
        write_report(run_dir, rep)
        log('preflight failed: no step was run. Fix the failed checks (or use --allow-stale for binaries).')
        log(f'report: {run_dir}/report.html')
        return 2
    ctx['bspice'] = pin_bspice(ctx['bspice'], stamp, log)
    res = schedule(entries, ctx, run_dir, tier, args.jobs, log)
    rep['entries'] = [res[e['id']] for e in entries if e['id'] in res]
    s = {'pass': sum(r['pass'] for r in rep['entries']), 'fail': sum(r['fail'] for r in rep['entries']), 'skip': sum(r['skip'] for r in rep['entries']),
         'steps_skipped': sum(1 for r in rep['entries'] if r['status'] == 'skipped')}
    bad = [r for r in rep['entries'] if r['status'] in ('fail', 'timeout', 'error') and r['p0']]
    badskip = [r for r in rep['entries'] if r['status'] == 'skipped' and r['p0']]
    s['verdict'] = 'FAIL' if bad else ('INCOMPLETE' if (badskip and args.strict_skips) else 'PASS')
    rep['summary'] = s
    rep['wall_s'] = time.time() - t00
    write_report(run_dir, rep)
    log(f'{s["verdict"]}: {s["pass"]} pass, {s["fail"]} fail, {s["skip"]} skipped checks, {s["steps_skipped"]} steps skipped, wall {rep["wall_s"]:.0f} s')
    log(f'report: {run_dir}/report.html and report.json')
    shutil.rmtree(os.path.join(run_dir, 'tmp'), ignore_errors=True)
    return 1 if bad else (3 if (badskip and args.strict_skips) else 0)


if __name__ == '__main__':
    sys.exit(main())
