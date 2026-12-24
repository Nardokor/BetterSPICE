#!/usr/bin/env python3
"""Performance tests P1 to P15 (beta suite, WP5).

  python tools/test/perf.py [--only P1,P4] [--repeats 5] [--quick] [--baseline FILE] [--write-baseline FILE]

One JSON line per test on stdout (the runner contract), details in $BS_TEST_RUN_DIR/perf-results.json (or ./perf-results.json).
Rules (plan section 3.1):
  * one warm-up run is thrown away, then --repeats runs (5; 7 for UI timings);
  * throughput tests report the MINIMUM, latency and frame time tests the MEDIAN (and p99 where the test has it);
  * the quiet-machine flag is sampled before and after: CPU under 25 % over a few seconds, no cargo, rustc, ngspice, bspice,
    betterspice or harness process, free RAM >= 8 GB. If the machine is not quiet every row is marked noisy and a row over its
    limit is repeated up to 3 times; when it is still over, the row is reported as SKIPPED with "noisy ... advisory" (never as a
    pass, never as a failure);
  * thresholds in perf-thresholds.json; a stored baseline of the previous release from the same PC (--baseline) adds a warning
    when a value is more than 25 % worse.
Tests that need something this PC may not have (the 578-part board in BS_BIG_BOARD, a served UI, the real-app harness, WSL) are
reported as skipped with the reason, never as passed.
"""
import argparse, json, os, re, statistics, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, '..', '..'))
sys.path.insert(0, HERE)
import run_tier as rt  # noqa: E402

TH = json.load(open(os.path.join(HERE, 'perf-thresholds.json'), encoding='utf-8'))
BSPICE = os.environ.get('BSPICE_BIN') or rt.find_bspice()
OUT = os.environ.get('BS_TEST_RUN_DIR') or '.'
TMP = os.environ.get('TMP') or os.path.join(OUT, 'perf-tmp')
os.makedirs(TMP, exist_ok=True)
ENV = dict(os.environ, BSPICE_PORT='1', PYTHONIOENCODING='utf-8')
ENV.setdefault('BSPICE_PSPICE', 'off')  # PSpice is never started, unless BSPICE_PSPICE names it
RESULTS = {}


def sh(cmd, timeout=300, env=None, cwd=REPO):
    t0 = time.perf_counter()
    r = subprocess.run(cmd, cwd=cwd, env=env or ENV, stdin=subprocess.DEVNULL, capture_output=True, text=True, encoding='utf-8', errors='replace', timeout=timeout)
    return r, (time.perf_counter() - t0) * 1000


def stat(vals, how):
    s = sorted(vals)
    if how == 'min':
        return s[0]
    if how == 'p99':
        return s[min(len(s) - 1, int(len(s) * 0.99))]
    return statistics.median(s)


def peak_wset(cmd, timeout=600):
    """Run cmd, sample the working set of the process tree every 20 ms, return (peak bytes, wall ms, rc)."""
    import psutil
    t0 = time.perf_counter()
    p = subprocess.Popen(cmd, cwd=REPO, env=ENV, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    ps = psutil.Process(p.pid)
    peak = 0
    while p.poll() is None:
        try:
            peak = max(peak, ps.memory_info().rss + sum(c.memory_info().rss for c in ps.children(recursive=True)))
        except psutil.Error:
            pass
        if time.perf_counter() - t0 > timeout:
            p.kill(); break
        time.sleep(0.02)
    return peak, (time.perf_counter() - t0) * 1000, p.returncode


# --------------------------------------------------------------- the tests: each returns {metric: value} or raises Skip
class Skip(Exception):
    pass


def measure(fn, repeats, how, warm=True):
    if warm:
        fn()
    vals = [fn() for _ in range(repeats)]
    return stat(vals, how), vals


def cli_wall(example, extra=()):
    out = os.path.join(TMP, 'perf-out.csv')

    def one():
        r, ms = sh([BSPICE, 'tran', example, '--out', out, *extra], timeout=600)
        if r.returncode:
            raise RuntimeError(f'bspice tran {example} exit {r.returncode}: {r.stdout[-200:]} {r.stderr[-200:]}')
        return ms
    return one


def wasm_bench(example, secs=2):
    def one():
        r, _ = sh(['node', 'tools/qa/wasm-live-bench.mjs', '--flat-out', '--secs', str(secs), example], timeout=120)
        m = re.search(r'load (\d+) ms.*?([\d.]+) us/step wall', r.stdout)
        if not m:
            raise RuntimeError('no bench line: ' + (r.stdout + r.stderr)[-300:])
        return float(m.group(2)), float(m.group(1))
    return one


def big_board():
    # BS_BIG_BOARD, else the big_board line of local-tests.txt (this PC's files): P3q and P6 skipped on a PC that has it (T1)
    p = os.environ.get('BS_BIG_BOARD', '') or rt.local_test_path('big_board')
    if not p or not os.path.exists(p):
        raise Skip('the 578-part board is not here (set BS_BIG_BOARD to its .bsc; it lives in the git-ignored projects folder) and needs BSPICE_MODELS')
    # a board of this PC that does not load is no speed measure (the one in local-tests.txt has a floating gate, E_FLOATING_NET,
    # in 0.9.0 as now): say so as a skip, as for a missing board
    r = subprocess.run([BSPICE, 'validate', p], capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL, env=dict(os.environ, BSPICE_PORT='1'))
    if r.returncode != 0:
        errs = [ln for ln in r.stdout.splitlines() if '"severity":"Error"' in ln]
        raise Skip(f'the board {os.path.basename(p)} does not load ({len(errs)} error(s), first: {errs[0][:160] if errs else r.stdout[-160:]}): fix the board or point BS_BIG_BOARD at one that loads')
    return p


def t_p1(a):
    v, s = measure(cli_wall('examples/basics/lc-tank.bsc'), a.repeats, 'min')
    return {'ms': v}, s


def t_p2(a):
    v, s = measure(cli_wall('examples/switching-converters/buck-12v-to-5v.bsc'), a.repeats, 'min')
    return {'ms': v}, s


def t_p3q(a):
    f = big_board()
    v, s = measure(cli_wall(f, ('--stop', '20u')), max(2, a.repeats // 2), 'min', warm=False)
    return {'s': v / 1000}, s


def _wasm(example):
    def run(a):
        fn = wasm_bench(example)
        fn()
        rows = [fn() for _ in range(a.repeats)]
        return {'us_per_step': min(r[0] for r in rows), 'load_ms': stat([r[1] for r in rows], 'median')}, [r[0] for r in rows]
    return run


def t_p4(a):
    return _wasm('examples/basics/lc-tank.bsc')(a)


def t_p5(a):
    return _wasm('examples/switching-converters/buck-12v-to-5v.bsc')(a)


def t_p6(a):
    return _wasm(big_board())(a)


def t_p7(a):
    raise Skip('P7 needs a native live bench (sim seconds per wall second through bs-live on the real exe): not written yet, tracked in the WP5 report')


def harness_run(script, args=(), timeout=400):
    ex, d = rt.harness_paths()
    if not os.path.exists(ex):
        raise Skip(f'the real-app harness exe is not built ({ex}); run tools/test/harness.sh')
    scr = os.path.join(TMP, 'harness-scratch')
    os.makedirs(scr, exist_ok=True)
    ident = os.environ.get('BS_HARNESS_ID', 'app.betterspice.wp5harness')
    port = os.environ.get('BS_HARNESS_PORT', '9345')
    cmd = [sys.executable, 'tools/qa/real-exe.py', '--exe', ex, '--scratch', scr, '--examples', os.path.join(d, 'examples'), '--timeout', str(timeout),
           '--identifier', ident, '--port', port, '--', 'node', script, *args]
    r, ms = sh(cmd, timeout=timeout + 60)
    return r.stdout + r.stderr, r.returncode, ms


def t_p8(a):
    out, rc, _ = harness_run('tools/qa/scope-fps-real.mjs', timeout=300)
    rows = re.findall(r'(\d+) fps, 99 % of frames within ([\d.]+) ms', out)
    if not rows:
        raise RuntimeError('no fps lines: ' + out[-300:])
    return {'fps': min(float(f) for f, _ in rows), 'p99_ms': max(float(p) for _, p in rows)}, [float(f) for f, _ in rows]


def t_p10(a):
    out, rc, _ = harness_run('tools/qa/app-start-time.mjs', timeout=200)
    m = re.search(r'app-start: port (\d+) ms, ui ready (\d+) ms, first example (\d+) ms', out)
    if not m:
        raise RuntimeError('no app-start line: ' + out[-300:])
    return {'port_ms': float(m.group(1)), 'ui_ready_ms': float(m.group(2))}, [float(m.group(1)), float(m.group(2)), float(m.group(3))]


def t_p12(a):
    out, rc, _ = harness_run('tools/qa/app-start-time.mjs', timeout=200)
    m = re.search(r'open examples: median (\d+) ms, max (\d+) ms', out)
    if not m:
        raise RuntimeError('no open-examples line: ' + out[-300:])
    return {'example_ms': float(m.group(1))}, [float(m.group(1)), float(m.group(2))]


def served_ui(script, args=()):
    """Start the vite dev server on a free port, run a browser script from tools/qa against it, stop the server."""
    ui = os.path.join(REPO, 'ui')
    port = rt.socket.socket()
    port.bind(('127.0.0.1', 0))
    pn = port.getsockname()[1]
    port.close()
    srv = subprocess.Popen(['node', os.path.join('node_modules', 'vite', 'bin', 'vite.js'), '--port', str(pn), '--strictPort', '--host', '127.0.0.1'], cwd=ui, env=ENV,
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        t0 = time.time()
        while not rt.listening(pn):
            if time.time() - t0 > 60 or srv.poll() is not None:
                raise RuntimeError('vite dev server did not start')
            time.sleep(0.5)
        r, ms = sh(['node', script, '--url', f'http://127.0.0.1:{pn}/', *args], timeout=600)
        return r.stdout + r.stderr, r.returncode
    finally:
        rt.kill_tree(srv)


CHROME = os.environ.get('CHROME', 'C:/Program Files/Google/Chrome/Application/chrome.exe')


def need_chrome():
    if not os.path.exists(CHROME):
        raise Skip(f'no Chrome at {CHROME} (tools/qa/lib.mjs drives it headless; set CHROME)')


def t_p11(a):
    need_chrome()
    out, rc = served_ui('tools/qa/startup.mjs', ['--runs', '5'])
    m = re.search(r'^\s*ready\s+([\d.]+)', out, re.M)
    e = re.search(r'^\s*engine\s+([\d.]+)', out, re.M)
    b = re.search(r'^\s*jsonKB\s+([\d.]+)', out, re.M)
    if rc or not m:
        raise RuntimeError('startup.mjs: ' + out[-300:])
    return {'ready_ms': float(m.group(1)), 'engine_ms': float(e.group(1)) if e else 0.0, 'json_kb': float(b.group(1)) if b else 0.0}, [float(m.group(1))]


def t_p13(a):
    need_chrome()
    out, rc = served_ui('tools/qa/library-perf.mjs')
    ms = [float(x) for x in re.findall(r'"ms":\s*([\d.]+)', out)]
    if rc or not ms:
        raise RuntimeError('library-perf.mjs: ' + out[-300:])
    return {'query_max_ms': max(ms), 'query_median_ms': statistics.median(ms)}, ms


def t_p14(a):
    need_chrome()
    out, rc = served_ui('tools/qa/analysis-perf.mjs', ['--stress', '2000'])
    rows = re.findall(r'^(.*?): (\d+) ms to plot', out, re.M)
    small = [float(v) for k, v in rows if 'stress' not in k]
    if rc or not small:
        raise RuntimeError('analysis-perf.mjs: ' + out[-300:])
    stress = [float(v) for k, v in rows if 'stress' in k]
    return {'small_plot_ms': statistics.median(small), 'stress_plot_ms': max(stress) if stress else 0.0}, small


def t_p9(a):
    raise Skip('P9 compares two builds on one PC (A/B): run tools/qa/scope-perf.mjs and timebase-fps.mjs by hand at release time')


def t_p15(a):
    f = 'examples/switching-converters/buck-12v-to-5v.bsc'
    try:
        import psutil  # noqa: F401
    except ImportError:
        raise Skip('psutil missing')
    out = os.path.join(TMP, 'p15.csv')
    res = {}
    for stop, steps_est in (('10m', 0.2e6),):
        peak, ms, rc = peak_wset([BSPICE, 'tran', f, '--stop', stop, '--out', out])
        n = max(1, sum(1 for _ in open(out, 'rb')) - 1)
        os.remove(out)
        res[stop] = peak / n
    return {'bytes_per_step': max(res.values())}, list(res.values())


def t_p15b(a):
    f = 'examples/switching-converters/buck-12v-to-5v.bsc'
    out = os.path.join(TMP, 'p15b.csv')
    peak, ms, rc = peak_wset([BSPICE, 'tran', f, '--stop', '100m', '--out', out], timeout=900)
    n = max(1, sum(1 for _ in open(out, 'rb')) - 1)
    os.remove(out)
    return {'bytes_per_step': peak / n}, [peak / n]


TESTS = {'P1': t_p1, 'P2': t_p2, 'P3q': t_p3q, 'P4': t_p4, 'P5': t_p5, 'P6': t_p6, 'P7': t_p7, 'P8': t_p8, 'P9': t_p9, 'P10': t_p10,
         'P11': t_p11, 'P12': t_p12, 'P13': t_p13, 'P14': t_p14, 'P15': t_p15, 'P15b': t_p15b}
QUICK = ['P1', 'P2', 'P3q', 'P4', 'P5', 'P6', 'P15']


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--only', default='')
    ap.add_argument('--repeats', type=int, default=5)
    ap.add_argument('--quick', action='store_true', help='the quick performance gate: P1 P2 P3q P4 P5 P6 P15')
    ap.add_argument('--baseline', default='')
    ap.add_argument('--write-baseline', default='')
    a = ap.parse_args()
    ids = [x for x in a.only.split(',') if x] or (QUICK if a.quick else list(TESTS))
    q0 = rt.quiet_flag(3)
    base = json.load(open(a.baseline, encoding='utf-8')) if a.baseline and os.path.exists(a.baseline) else {}
    bad = 0
    for pid in ids:
        th = TH['tests'].get(pid, {})
        t0 = time.time()
        noisy = not q0['quiet']
        try:
            attempts = 0
            while True:
                attempts += 1
                vals, samples = TESTS[pid](a)
                over = [f'{k} {v:.4g} > {th["limits"][k]}' for k, v in vals.items() if k in th.get('limits', {}) and v > th['limits'][k]]
                under = [f'{k} {v:.4g} < {th["mins"][k]}' for k, v in vals.items() if k in th.get('mins', {}) and v < th['mins'][k]]
                if not (over or under) or attempts >= (3 if noisy else 1):
                    break
            q1 = rt.quiet_flag(2)
            noisy = noisy or not q1['quiet']
            warn = []
            for k, v in vals.items():
                b = base.get(pid, {}).get(k)
                if b and v > b * 1.25 and k in th.get('limits', {}):
                    warn.append(f'{k} {v:.4g} is {100 * (v / b - 1):.0f} % worse than the baseline {b:.4g}')
            RESULTS[pid] = {'values': vals, 'samples': samples, 'noisy': noisy, 'attempts': attempts, 'over': over + under, 'warn': warn}
            msg = ', '.join(f'{k}={v:.4g}' for k, v in vals.items()) + (' NOISY' if noisy else '') + (' | ' + '; '.join(warn) if warn else '')
            if over or under:
                if noisy:
                    print(json.dumps({'id': pid, 'ok': False, 'skip': True, 'ms': int((time.time() - t0) * 1000),
                                      'msg': f'noisy machine, over the limit (advisory): {"; ".join(over + under)} [{msg}]'}))
                else:
                    bad += 1
                    print(json.dumps({'id': pid, 'ok': False, 'skip': False, 'ms': int((time.time() - t0) * 1000), 'msg': f'{"; ".join(over + under)} [{msg}]'}))
            else:
                print(json.dumps({'id': pid, 'ok': True, 'skip': False, 'ms': int((time.time() - t0) * 1000), 'msg': msg}))
        except Skip as ex:
            RESULTS[pid] = {'skipped': str(ex)}
            print(json.dumps({'id': pid, 'ok': False, 'skip': True, 'ms': 0, 'msg': str(ex)}))
        except Exception as ex:
            bad += 1
            RESULTS[pid] = {'error': str(ex)}
            print(json.dumps({'id': pid, 'ok': False, 'skip': False, 'ms': int((time.time() - t0) * 1000), 'msg': f'error: {str(ex)[:300]}'}))
        sys.stdout.flush()
    doc = {'version': rt.workspace_version(), 'commit': rt.git('rev-parse', 'HEAD'), 'quiet_start': q0, 'results': RESULTS}
    json.dump(doc, open(os.path.join(OUT, 'perf-results.json'), 'w', encoding='utf-8'), indent=1)
    if a.write_baseline:
        json.dump({k: v['values'] for k, v in RESULTS.items() if 'values' in v}, open(a.write_baseline, 'w', encoding='utf-8'), indent=1)
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
