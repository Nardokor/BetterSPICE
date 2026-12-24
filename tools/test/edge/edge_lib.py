"""Shared helpers of the edge-case suites (beta WP4): run the bspice CLI headless under a timeout and a memory limit,
report one JSON line per check (the runner contract of tools/test/README.md), talk JSON-RPC to `bspice mcp`.

Every check is `check(id, ok, msg, bug=None, ms=None, skip=False)`. A check that fails because of a known bug carries the
bug id (D01 ...) in its message, so Phase 3 finds its input by grepping the report.
"""
import json, os, re, subprocess, sys, tempfile, threading, time

try:
    import psutil
except ImportError:  # the suites still run, only without the memory limit
    psutil = None

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, '..', '..', '..'))
FIX = os.path.join(HERE, 'fixtures')
MB = 2 ** 20


def find_bspice():
    for k in ('BSPICE_BIN', 'BSPICE', 'BSPICE_EXE'):
        if os.environ.get(k) and os.path.exists(os.environ[k]):
            return os.environ[k]
    t = os.environ.get('CARGO_TARGET_DIR') or os.path.join(REPO, 'target')
    c = [os.path.join(t, p, 'bspice.exe' if os.name == 'nt' else 'bspice') for p in ('quick', 'release')]
    c = [x for x in c if os.path.exists(x)]
    return max(c, key=os.path.getmtime) if c else None


B = find_bspice()
ENV = dict(os.environ)
ENV['BSPICE_PORT'] = '1'      # headless: never touch an open window
ENV['BSPICE_HEADLESS'] = '1'
ENV.setdefault('BSPICE_PSPICE', 'off')  # PSpice is never started, unless BSPICE_PSPICE names it
ENV.pop('BSPICE_AGENT_TOKEN', None)
_ng = os.path.join(REPO, 'vendor', 'ngspice', 'bin', 'ngspice.dll')
if os.path.exists(_ng) and 'BSPICE_NGSPICE' not in ENV:
    ENV['BSPICE_NGSPICE'] = _ng

TMP = os.environ.get('BS_EDGE_TMP') or tempfile.mkdtemp(prefix='bs-edge-', dir=os.environ.get('BS_TMP') or None)
os.makedirs(TMP, exist_ok=True)

# where the fuzzers keep the inputs of a failing check: never inside TMP, which they delete on exit (FZ5 said "Inputs in
# <TMP>/fuzz-found" and removed that folder; the tier runner also removes <run>/tmp). Under the runner: <run>/found (T1)
FOUND = os.path.join(os.environ['BS_TEST_RUN_DIR'], 'found') if os.environ.get('BS_TEST_RUN_DIR') else os.path.normpath(TMP) + '-found'

_t0 = {}
RESULTS = []


def check(cid, ok, msg='', bug=None, ms=None, skip=False):
    """One JSON line on stdout. A failing check names its bug id first."""
    if ms is None:
        ms = int((time.time() - _t0.pop(cid, time.time())) * 1000)
    if not ok and not skip and bug:
        msg = f'{bug}: {msg}'
    if skip and not msg.endswith('skipped'):
        msg = f'{msg}: skipped'
    r = {'id': cid, 'ok': bool(ok) or bool(skip), 'skip': bool(skip), 'ms': ms, 'msg': str(msg)[:600]}
    RESULTS.append(r)
    print(json.dumps(r), flush=True)
    return ok


def begin(cid):
    _t0[cid] = time.time()


def finish():
    bad = [r for r in RESULTS if not r['ok']]
    print(f'# {len(RESULTS)} checks, {len(bad)} failed', file=sys.stderr, flush=True)
    return 1 if bad else 0


def put(rel, data, raw=False):
    p = os.path.join(TMP, rel)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    if isinstance(data, (dict, list)):
        data = json.dumps(data)
    with open(p, 'wb') as f:
        f.write(data if isinstance(data, bytes) else data.encode('utf-8'))
    return p.replace('\\', '/')


def fixture(name):
    return os.path.join(FIX, name).replace('\\', '/')


def kill_tree(pid):
    try:
        if psutil:
            p = psutil.Process(pid)
            for c in p.children(recursive=True):
                try:
                    c.kill()
                except Exception:
                    pass
            p.kill()
        else:
            subprocess.run(['taskkill', '/F', '/T', '/PID', str(pid)], capture_output=True)
    except Exception:
        pass


def run(args, timeout=30, stdin=None, cwd=None, max_rss_mb=None, max_out_mb=64, env=None, exe=None, read_kb=256):
    """Run bspice (or exe) with args. stdout and stderr go to files (a runaway message must not fill our memory); the first
    256 KB of each are returned. Kills the tree at the timeout, when the output passes max_out_mb or the RSS max_rss_mb.
    Returns dict rc, out, err, out_bytes, err_bytes, s, peak_mb, timeout, rss_killed, out_killed."""
    if exe is None:
        exe = B
    if exe is None:
        raise RuntimeError('no bspice binary: build it (cargo build --profile quick -p bs-cli --bin bspice) or set BSPICE_BIN')
    fo = tempfile.NamedTemporaryFile(dir=TMP, delete=False, suffix='.out')
    fe = tempfile.NamedTemporaryFile(dir=TMP, delete=False, suffix='.err')
    t0 = time.time()
    p = subprocess.Popen([exe] + [str(a) for a in args], stdin=subprocess.PIPE if stdin is not None else subprocess.DEVNULL,
                         stdout=fo, stderr=fe, env=env or ENV, cwd=cwd or TMP)
    st = {'peak': 0, 'rss_killed': False, 'out_killed': False, 'timeout': False, 'stop': False}

    def watch():
        pp = psutil.Process(p.pid) if psutil else None
        while not st['stop'] and p.poll() is None:
            try:
                if pp:
                    m = pp.memory_info().rss
                    for c in pp.children(recursive=True):
                        try:
                            m += c.memory_info().rss
                        except Exception:
                            pass
                    st['peak'] = max(st['peak'], m)
                    if max_rss_mb and m > max_rss_mb * MB:
                        st['rss_killed'] = True
                        kill_tree(p.pid)
                        return
                if os.path.getsize(fo.name) + os.path.getsize(fe.name) > max_out_mb * MB:
                    st['out_killed'] = True
                    kill_tree(p.pid)
                    return
            except Exception:
                pass
            time.sleep(0.05)

    th = threading.Thread(target=watch, daemon=True)
    th.start()
    try:
        if stdin is not None:
            try:
                p.stdin.write(stdin if isinstance(stdin, bytes) else stdin.encode('utf-8'))
                p.stdin.close()
            except Exception:
                pass
        p.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        st['timeout'] = True
        kill_tree(p.pid)
        try:
            p.wait(timeout=10)
        except Exception:
            pass
    st['stop'] = True
    th.join(timeout=2)
    fo.close()
    fe.close()
    ob, eb = os.path.getsize(fo.name), os.path.getsize(fe.name)
    with open(fo.name, 'rb') as fh:
        out = fh.read(read_kb * 1024).decode('utf-8', 'replace')
        fh.seek(max(0, ob - 2000))
        tail = fh.read().decode('utf-8', 'replace')
    err = open(fe.name, 'rb').read(256 * 1024).decode('utf-8', 'replace')
    for f in (fo.name, fe.name):
        try:
            os.remove(f)
        except Exception:
            pass
    return {'rc': p.returncode, 'out': out, 'tail': tail, 'err': err, 'out_bytes': ob, 'err_bytes': eb, 's': round(time.time() - t0, 2),
            'peak_mb': round(st['peak'] / MB), 'timeout': st['timeout'], 'rss_killed': st['rss_killed'], 'out_killed': st['out_killed']}


def diags(r):
    """The JSON diagnostics a command printed (one object per line)."""
    out = []
    for ln in (r['out'] + '\n' + r['err']).splitlines():
        ln = ln.strip()
        if ln.startswith('{'):
            try:
                out.append(json.loads(ln))
            except Exception:
                pass
    return out


def codes(r):
    return [d.get('code') for d in diags(r) if isinstance(d, dict)]


def longest_digits(text):
    """Longest run of digits in a message (a 300-digit number is a bug, D32)."""
    return max([len(m) for m in re.findall(r'\d+', text)] or [0])


def sane(r, max_s=30, max_msg=4096, max_digits=20):
    """The oracle every refusal shares: it ended by itself, did not run away, and its message is short and readable.
    Returns a list of problems (empty = fine)."""
    bad = []
    if r['timeout']:
        bad.append(f'no end within {max_s} s')
    if r['rss_killed']:
        bad.append(f'memory passed the limit (peak {r["peak_mb"]} MB)')
    if r['out_killed']:
        bad.append(f'output passed the limit ({(r["out_bytes"] + r["err_bytes"]) // MB} MB)')
    ds = [d for d in diags(r)]
    big = max([len(d.get('message', '')) + len(d.get('fix', '')) for d in ds] or [0])
    if big > max_msg:
        bad.append(f'a message of {big} bytes')
    if r['err_bytes'] > max_msg * 4:
        bad.append(f'stderr of {r["err_bytes"]} bytes')
    ld = max([longest_digits(d.get('message', '') + ' ' + d.get('fix', '')) for d in ds] or [0])
    if ld > max_digits:
        bad.append(f'a number of {ld} digits in a message')
    return bad


def rc_circuit(**kw):
    return {'bsc': 1, 'name': 'edge', 'parts': [
        {'id': 'V1', 'type': 'vdc', 'pins': [[10, 0], [0, 0]], 'p': {'v': kw.get('v', 5)}},
        {'id': 'R1', 'type': 'res', 'pins': [[10, 0], [20, 0]], 'p': {'r': kw.get('r', 1000)}},
        {'id': 'C1', 'type': 'cap', 'pins': [[20, 0], [0, 0]], 'p': {'c': kw.get('c', 1e-6)}},
        {'id': 'G0', 'type': 'gnd', 'pins': [[0, 0]]}],
        'wires': [], 'labels': [{'name': 'a', 'at': [10, 0]}, {'name': 'b', 'at': [20, 0]}], 'probes': []}


def ladder(n, freq=1000.0):
    parts = [{'id': 'V1', 'type': 'vsin', 'pins': [[10, 0], [0, 0]], 'p': {'amp': 1, 'freq': freq}}]
    for i in range(n):
        x = 10 * (i + 1)
        parts.append({'id': f'R{i}', 'type': 'res', 'pins': [[x, 0], [x + 10, 0]], 'p': {'r': 10}})
        parts.append({'id': f'C{i}', 'type': 'cap', 'pins': [[x + 10, 0], [0, 0]], 'p': {'c': 1e-9}})
    parts.append({'id': 'G0', 'type': 'gnd', 'pins': [[0, 0]]})
    return {'bsc': 1, 'name': 'ladder', 'parts': parts, 'wires': [], 'labels': [], 'probes': []}


class Mcp:
    """A JSON-RPC client of `bspice mcp` (headless). send() writes one line, recv() waits for one answer line."""

    def __init__(self, cwd=None, env=None, exe=None):
        e = dict(env or ENV)
        self.p = subprocess.Popen([exe or B, 'mcp'], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  env=e, cwd=cwd or TMP)
        self.lines = []
        self.err = []
        self.cv = threading.Condition()
        self.n = 0
        threading.Thread(target=self._rd, daemon=True).start()
        threading.Thread(target=self._rde, daemon=True).start()

    def _rd(self):
        try:
            for ln in self.p.stdout:
                with self.cv:
                    self.lines.append(ln.decode('utf-8', 'replace').rstrip('\r\n'))
                    self.cv.notify_all()
        except Exception:
            pass
        with self.cv:
            self.lines.append(None)
            self.cv.notify_all()

    def _rde(self):
        try:
            for ln in self.p.stderr:
                self.err.append(ln.decode('utf-8', 'replace'))
        except Exception:
            pass

    def alive(self):
        return self.p.poll() is None

    def send_raw(self, data):
        try:
            self.p.stdin.write(data if isinstance(data, bytes) else data.encode('utf-8'))
            self.p.stdin.flush()
            return True
        except Exception:
            return False

    def send(self, obj):
        return self.send_raw(json.dumps(obj) + '\n')

    def recv(self, timeout=30):
        """The next stdout line (str), or None at end of stream, or '' at timeout."""
        end = time.time() + timeout
        with self.cv:
            while not self.lines:
                left = end - time.time()
                if left <= 0:
                    return ''
                self.cv.wait(left)
            return self.lines.pop(0)

    def call(self, method, params=None, timeout=30):
        self.n += 1
        i = self.n
        self.send({'jsonrpc': '2.0', 'id': i, 'method': method, **({'params': params} if params is not None else {})})
        ln = self.recv(timeout)
        if not ln:
            return None, ln
        try:
            return json.loads(ln), ln
        except Exception:
            return None, ln

    def init(self):
        r, _ = self.call('initialize', {'protocolVersion': '2024-11-05', 'capabilities': {}, 'clientInfo': {'name': 'edge', 'version': '0'}})
        self.send({'jsonrpc': '2.0', 'method': 'notifications/initialized'})
        return r

    def tool(self, name, args=None, timeout=60):
        return self.call('tools/call', {'name': name, 'arguments': args or {}}, timeout)

    def close(self):
        try:
            self.p.stdin.close()
        except Exception:
            pass
        try:
            self.p.wait(timeout=5)
        except Exception:
            kill_tree(self.p.pid)
        return self.p.returncode


def main_guard(fn):
    """Run a suite function, turn an exception into one failing check."""
    try:
        fn()
    except Exception as e:  # a broken harness must not look like a pass
        import traceback
        check('harness-error', False, f'{type(e).__name__}: {e} ' + traceback.format_exc()[-300:].replace('\n', ' | '))
    return finish()
