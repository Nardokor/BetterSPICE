#!/usr/bin/env python3
"""Edge-case and robustness suites of the beta test suite (WP4). One JSON line per check on stdout.

  python tools/test/edge/edge_suite.py <group> [--only ID,ID] [--list]

Groups (each is one runner entry, see tools/test/tiers.d/wp4.json):
  bugs       the regression tests of D01 to D06 and D31 to D35 (they stay failing until Phase 3 fixes the bug)
  bugs-long  the three of them that run into a limit (D03, D04, D34), so they get their own lane
  circuit    E02 E05 E06 E07 E09 E10 (lone labels, ranges, time spans, memory estimate, one circuit per failure code)
  big        E13 (20k and 100k part ladders with time and memory budgets)
  files      F02 (format version, CLI against the UI) and F03 (old release trees)
  import     I02 (ZIP structure of .epro files)
  vendor     M02 M04 (encrypted models without PSpice, the user's own lib)
  agent      A01 A03 A07 (MCP protocol, concurrent headless edits, estimate on the MCP path)

Needs a fresh bspice (BSPICE_BIN, set by run_tier.py). Always headless (BSPICE_PORT=1), every call under a timeout.
"""
import json, os, random, shutil, subprocess, sys, time, zipfile, io

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from edge_lib import *  # noqa

CASES = {}


def case(group, cid):
    def deco(fn):
        CASES.setdefault(group, []).append((cid, fn))
        return fn
    return deco


def refused(r):
    """The command said no: non-zero exit with a message."""
    return (not r['timeout']) and r['rc'] not in (0, None) and bool((r['out'] + r['err']).strip())


# ---------------------------------------------------------------- the bug regression tests (they fail until fixed)

@case('bugs', 'D01-zip-bomb-message-size')
def d01():
    """A 1 MB .epro holding a 1 GiB entry gave an error message of 1,073,742,133 bytes, 3 GB of RAM and 12 s (zip.rs:73)."""
    p = os.path.join(TMP, 'bomb.epro')
    with zipfile.ZipFile(p, 'w', zipfile.ZIP_DEFLATED, compresslevel=1) as z:
        with z.open('project.json', 'w', force_zip64=True) as h:
            blk = b' ' * (16 * MB)
            for _ in range(64):
                h.write(blk)
    r = run(['import', p, '--out', os.path.join(TMP, 'bomb.bsc')], timeout=40, max_rss_mb=1200, max_out_mb=16)
    os.remove(p)
    bad = sane(r, max_s=10)
    if r['s'] > 10 and not r['timeout']:
        bad.append(f'{r["s"]} s')
    check('D01-zip-bomb-message-size', not bad and r['rc'] == 1,
          f'rc {r["rc"]}, {r["s"]} s, peak {r["peak_mb"]} MB, output {(r["out_bytes"] + r["err_bytes"])} bytes; ' + '; '.join(bad), bug='D01')


def conc_edit(cid, base, mkargs, expect, trials=2, n=8):
    lost_all = []
    for t in range(trials):
        f = put(f'{cid}/c{t}.bsc', base)
        procs = []
        for i in range(n):
            procs.append(subprocess.Popen([B, 'app', '--file', f] + mkargs(i), stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                          stderr=subprocess.PIPE, env=ENV, cwd=TMP))
        done = []
        for i, pr in enumerate(procs):
            try:
                o, e = pr.communicate(timeout=60)
            except subprocess.TimeoutExpired:
                kill_tree(pr.pid)
                o, e = pr.communicate()
            done.append((pr.returncode, (o + e).decode('utf-8', 'replace')))
        try:
            d = json.load(open(f, encoding='utf-8'))
        except Exception as ex:
            lost_all.append(f'trial {t}: file unreadable {ex}')
            continue
        # an edit that was said to be saved (exit 0) must be in the file, otherwise it was lost silently
        lost = [i for i, (rc, _) in enumerate(done) if rc == 0 and not expect(d, i)]
        if lost:
            lost_all.append(f'trial {t}: edits {lost} reported saved but are not in the file')
    return lost_all


@case('bugs', 'D02-concurrent-edits-keep-every-part')
def d02():
    """8 parallel `bspice app --file f apply` runs all said saved and the file kept 3 or 4 of the 8 parts."""
    def args(i):
        ops = json.dumps([{'op': 'add', 'part': {'type': 'res', 'id': f'RX{i}', 'pins': [[100 + 10 * i, 0], [100 + 10 * i, 4]], 'p': {'r': 1000}}}])
        return ['apply', '--ops', ops]
    lost = conc_edit('d02', rc_circuit(), args, lambda d, i: any(p['id'] == f'RX{i}' for p in d['parts']))
    check('D02-concurrent-edits-keep-every-part', not lost, '; '.join(lost) or 'every edit kept', bug='D02')


@case('bugs', 'D05-missing-vendor-library-is-an-error')
def d05():
    r = run(['validate', fixture('missing_lib.bsc')], timeout=20)
    errs = [d for d in diags(r) if d.get('severity') == 'Error' and 'does-not-exist' in json.dumps(d)]
    check('D05-missing-vendor-library-is-an-error', r['rc'] == 1 and bool(errs),
          f'validate rc {r["rc"]} with {len(errs)} error naming the missing lib (a Warning "runs in Simulate" only: the board then fails 44 to 85 s into Simulate)', bug='D05')


@case('bugs', 'D06-lone-net-label-is-reported')
def d06():
    r = run(['validate', fixture('typo.bsc')], timeout=20)
    named = [d for d in diags(r) if 'R1' in d.get('parts', []) or 'VCX' in d.get('message', '')]
    check('D06-lone-net-label-is-reported', bool(named),
          f'validate says nothing about R1 whose top pin is on the label VCX that no other pin carries ({len(diags(r))} diagnostics)', bug='D06')


@case('bugs', 'D31-bsc-version-checked-like-the-ui')
def d31():
    """bsc 99, 0 and a missing key: the CLI ran them, the UI refuses them (normalizeDoc accepts only 1)."""
    bad = []
    for f in ('v99.bsc', 'v0.bsc', 'nover.bsc'):
        r = run(['validate', fixture(f)], timeout=20)
        refuses = r['rc'] not in (0, None) or any(d.get('severity') == 'Error' for d in diags(r))
        if not refuses:
            bad.append(f)
    check('D31-bsc-version-checked-like-the-ui', not bad, 'validate accepts ' + ', '.join(bad) + ' (the UI refuses them)' if bad else 'all refused', bug='D31')


@case('bugs', 'D32-no-300-digit-numbers-in-messages')
def d32():
    bad = []
    r = run(['tran', fixture('rc.bsc'), '--stop', '1e300'], timeout=20)
    if sane(r) or not refused(r):
        bad.append('tran --stop 1e300: ' + ('; '.join(sane(r)) or 'ran'))
    r = run(['ac', fixture('rc.bsc'), '--source', 'V1', '--fstart', '1e-300', '--fstop', '1e300', '--ppd', '1000'], timeout=20)
    if sane(r) or not refused(r):
        bad.append('ac 1e-300..1e300: ' + ('; '.join(sane(r)) or 'ran'))
    check('D32-no-300-digit-numbers-in-messages', not bad, ' | '.join(bad) or 'short messages', bug='D32')


@case('bugs', 'D33-singular-message-does-not-mislead')
def d33():
    r = run(['tran', fixture('topo_extreme_vals.bsc'), '--stop', '1m'], timeout=30)
    d = [x for x in diags(r) if x.get('code') == 'E_SINGULAR']
    txt = ' '.join(x.get('fix', '') + x.get('message', '') for x in d)
    # net b is wired to R1, C1 and R2: telling the user to connect it to ground is wrong advice
    misleading = bool(d) and 'Connect net b to ground' in txt
    check('D33-singular-message-does-not-mislead', not misleading,
          'E_SINGULAR for a connected net (the matrix spans 30 decades) says "' + (d[0].get('fix', '')[:80] if d else '') + '"', bug='D33')


@case('bugs', 'D35-absurd-model-value-refused-at-load')
def d35():
    r = run(['validate', fixture('topo_diode_is_huge.bsc')], timeout=20)
    err = [d for d in diags(r) if d.get('severity') == 'Error']
    check('D35-absurd-model-value-refused-at-load', r['rc'] == 1 and bool(err),
          f'diode IS = 1e18 A: validate rc {r["rc"]}, {len(err)} errors (op then fails late with E_NEWTON)', bug='D35')


# D03, D04, D34 run into a limit: their own group

@case('bugs-long', 'D03-long-transient-has-a-budget')
def d03():
    """1 MHz sine for 10 s: no estimate, 5 GB after 45 s and rising. Right: refuse or stop within the budget, memory under 1.5 GB."""
    r = run(['tran', fixture('sine.bsc'), '--stop', '10', '--out', os.path.join(TMP, 'x.csv')], timeout=25, max_rss_mb=1500, max_out_mb=64)
    ok = not r['timeout'] and not r['rss_killed'] and refused(r)
    check('D03-long-transient-has-a-budget', ok, f'rc {r["rc"]}, {r["s"]} s, peak {r["peak_mb"]} MB' + (', ran on until killed' if r['timeout'] or r['rss_killed'] else '') + ': ' + ' '.join(sane(r)), bug='D03')


@case('bugs-long', 'D04-20k-ladder-default-step')
def d04():
    f = put('lad20k.bsc', ladder(20000))
    r = run(['tran', f, '--stop', '1m', '--out', os.path.join(TMP, 'lad.csv')], timeout=40, max_rss_mb=2000)
    # Phase 3 (F1): the Auto step of this ladder is 20 ns on purpose (the RC of one section, 10 ns, over 20, capped at
    # 50,000 steps). On the 200-section ladder it is 80 times closer to ngspice than 10 us (0.006 mV against 0.47 mV),
    # so it is an accuracy choice, not a wrong step. What was the bug: the run went on until killed (4.3 GB, no result).
    # Right now: a result within the time, or a refusal at once that names the step, its Auto reason and --max-step.
    said = 'E_MEMORY' in r['out'] + r['err'] and '--max-step' in r['out'] + r['err'] and 'Auto:' in r['out'] + r['err']
    ok = not r['timeout'] and not r['rss_killed'] and (r['rc'] == 0 or (r['rc'] == 1 and said and r['s'] < 20))
    check('D04-20k-ladder-default-step', ok,
          f'20,000-section ladder, tran 1 ms at the default step: rc {r["rc"]}, {r["s"]} s, peak {r["peak_mb"]} MB' + (', refused at once naming the Auto step and --max-step' if said else ''), bug='D04')


@case('bugs-long', 'D34-ngspice-command-has-a-timeout')
def d34():
    # the fix is a --timeout (default 600 s: a real ngspice run may take minutes). The test gives 20 s and wants the
    # run ended by bspice itself, with exit 1 and a message that names the limit
    r = run(['ngspice', fixture('loop.cir'), '--timeout', '20'], timeout=45)
    said = 'E_TIMEOUT' in r['out'] + r['err'] and '--timeout' in r['out'] + r['err']
    check('D34-ngspice-command-has-a-timeout', not r['timeout'] and r['rc'] == 1 and said,
          f'an endless .control loop: rc {r["rc"]}, {r["s"]} s' + (' (no end, killed by the test)' if r['timeout'] else '') + ('' if said else ', no E_TIMEOUT naming --timeout'), bug='D34')


# ---------------------------------------------------------------- E02 lone labels

def label_doc(parts, labels, wires=None):
    return {'bsc': 1, 'name': 'labels', 'parts': parts, 'wires': wires or [], 'labels': [{'name': n, 'at': a} for n, a in labels], 'probes': []}


def vr(v_at=((0, 0), (0, 4)), r_at=((10, 0), (10, 4))):
    return [{'id': 'V1', 'type': 'vdc', 'pins': [list(v_at[0]), list(v_at[1])], 'p': {'v': 5}},
            {'id': 'R1', 'type': 'res', 'pins': [list(r_at[0]), list(r_at[1])], 'p': {'r': 1000}},
            {'id': 'G0', 'type': 'gnd', 'pins': [[0, 4]]}, {'id': 'G1', 'type': 'gnd', 'pins': [[10, 4]]}]


@case('circuit', 'E02-lone-label-cases')
def e02():
    cases = [
        ('lone label on V1 and a misspelt one on R1 (typo.bsc)', json.load(open(fixture('typo.bsc'))), True, 'D06'),
        ('a resistor between two labels nothing else carries (fl3.bsc)', json.load(open(fixture('fl3.bsc'))), True, 'D06'),
        ('V1 pin + carries only a label and R1 hangs free', label_doc(vr(), [('VCC', [0, 0])], []), True, None),
        ('same label on both pins: connected, nothing to say', label_doc(vr(), [('VCC', [0, 0]), ('VCC', [10, 0])]), False, None),
        ('a wire joins the pins: nothing to say', label_doc(vr(), [], [[0, 0, 10, 0]]), False, None),
        ('no label, no wire (the control that warns today)', json.load(open(fixture('fl1.bsc'))), True, None),
    ]
    for i, (name, doc, expect_diag, bug) in enumerate(cases):
        cid = f'E02-{i + 1}'
        begin(cid)
        f = put(f'e02/{i}.bsc', doc)
        r = run(['validate', f], timeout=20)
        n = len([d for d in diags(r) if d.get('severity') in ('Warning', 'Error')])
        ok = (n > 0) == expect_diag
        check(cid, ok, f'{name}: {n} warnings or errors, expected {"some" if expect_diag else "none"}', bug=bug)


# ---------------------------------------------------------------- E05 and E10, ranges and conditioning

@case('circuit', 'E05-absurd-values')
def e05():
    base = json.load(open(fixture('topo_diode_is_huge.bsc')))
    cases = [('diode IS 1e18 A', 'D1', 'is', 1e18), ('diode IS 1e3 A', 'D1', 'is', 1e3), ('diode N 1e6', 'D1', 'n', 1e6),
             ('diode IS -1e-14', 'D1', 'is', -1e-14), ('diode RS -1', 'D1', 'rs', -1)]
    for i, (name, pid, key, val) in enumerate(cases):
        cid = f'E05-{i + 1}'
        begin(cid)
        d = json.loads(json.dumps(base))
        for p in d['parts']:
            if p['id'] == pid:
                p['p'] = {key: val}
        f = put(f'e05/{i}.bsc', d)
        r = run(['validate', f], timeout=20)
        err = [x for x in diags(r) if x.get('severity') == 'Error']
        check(cid, r['rc'] == 1 and bool(err) and not sane(r), f'{name}: validate rc {r["rc"]}, {len(err)} errors', bug='D35')


# ---------------------------------------------------------------- E06 time spans and analysis arguments

E06 = [
    # id, args, must be refused (True) or may run (False)
    ('tran-stop-1fs', ['tran', 'rc', '--stop', '1f'], None),
    ('tran-stop-0', ['tran', 'rc', '--stop', '0'], True),
    ('tran-stop-negative', ['tran', 'rc', '--stop', '-1m'], True),
    ('tran-stop-text', ['tran', 'rc', '--stop', 'abc'], True),
    ('tran-stop-1e300', ['tran', 'rc', '--stop', '1e300'], True),
    ('tran-maxstep-0', ['tran', 'rc', '--stop', '1m', '--max-step', '0'], True),
    ('tran-maxstep-negative', ['tran', 'rc', '--stop', '1m', '--max-step', '-1u'], True),
    ('tran-1e9-steps', ['tran', 'rc', '--stop', '1000', '--max-step', '1u'], True),
    ('tran-1e300-steps', ['tran', 'rc', '--stop', '1e300', '--max-step', '1e-300'], True),
    ('ac-1e-300-1e300', ['ac', 'rc', '--source', 'V1', '--fstart', '1e-300', '--fstop', '1e300', '--ppd', '1000'], True),
    ('ac-fstart-0', ['ac', 'rc', '--source', 'V1', '--fstart', '0', '--fstop', '1k'], True),
    ('ac-fstop-below-fstart', ['ac', 'rc', '--source', 'V1', '--fstart', '1k', '--fstop', '1'], True),
    ('ac-ppd-0', ['ac', 'rc', '--source', 'V1', '--ppd', '0'], True),
    ('ac-ppd-1e9', ['ac', 'rc', '--source', 'V1', '--fstart', '1', '--fstop', '1e12', '--ppd', '1000000000'], True),
    ('dc-1e15-points', ['dc', 'rc', '--source', 'V1', '--start', '0', '--stop', '1e15', '--step', '1'], True),
    ('dc-step-0', ['dc', 'rc', '--source', 'V1', '--start', '0', '--stop', '5', '--step', '0'], True),
    ('dc-step-wrong-sign', ['dc', 'rc', '--source', 'V1', '--start', '0', '--stop', '5', '--step', '-1'], True),
    ('dc-unknown-source', ['dc', 'rc', '--source', 'NOPE', '--start', '0', '--stop', '5'], True),
    ('noise-no-output', ['noise', 'rc', '--source', 'V1'], True),
    ('noise-1e300', ['noise', 'rc', '--output', 'b', '--source', 'V1', '--fstart', '1e-300', '--fstop', '1e300'], True),
    ('tran-nan', ['tran', 'rc', '--stop', 'nan'], True),
    ('tran-inf', ['tran', 'rc', '--stop', 'inf'], True),
]


@case('circuit', 'E06-time-spans-and-arguments')
def e06():
    for cid, args, must in E06:
        cid = 'E06-' + cid
        begin(cid)
        a = [fixture('rc.bsc') if x == 'rc' else x for x in args]
        r = run(a, timeout=25, max_rss_mb=1500)
        bad = sane(r, max_s=25)
        if must is True and not refused(r):
            bad.append(f'was not refused (rc {r["rc"]})')
        if must is None and r['rc'] not in (0, 1, 2):
            bad.append(f'rc {r["rc"]}')
        check(cid, not bad, '; '.join(bad) or f'rc {r["rc"]}, {r["s"]} s', bug='D32' if any('digits' in b for b in bad) else None)


# ---------------------------------------------------------------- E07 memory estimate on every surface

@case('bugs-long', 'E07-app-surface-estimate')
def e07_app():
    """The MCP path (`bspice app simulate tran`) for 1 s at 2 ns: the 5e8 step limit lets through 150 GB of data."""
    r = run(['app', '--file', fixture('sine.bsc'), 'simulate', 'tran', '--stop', '1', '--max-step', '2n'], timeout=25, max_rss_mb=1500)
    check('E07-app-surface-estimate', not r['timeout'] and not r['rss_killed'] and refused(r),
          f'rc {r["rc"]}, {r["s"]} s, peak {r["peak_mb"]} MB', bug='D03')


@case('circuit', 'E07-small-runs-unharmed')
def e07_small():
    """A short run must still work and give rows: a budget must not refuse what fits."""
    out = os.path.join(TMP, 'small.csv')
    r = run(['tran', fixture('rc.bsc'), '--stop', '5m', '--out', out], timeout=25)
    rows = 0
    if os.path.exists(out):
        rows = sum(1 for _ in open(out, encoding='utf-8', errors='replace')) - 1
    check('E07-small-runs-unharmed', r['rc'] == 0 and rows > 50, f'rc {r["rc"]}, {rows} rows in {r["s"]} s')
    r = run(['tran', fixture('sine.bsc'), '--stop', '20u', '--out', out], timeout=25)
    rows = sum(1 for _ in open(out, encoding='utf-8', errors='replace')) - 1 if os.path.exists(out) else 0
    check('E07-fast-sine-20us', r['rc'] == 0 and rows > 20, f'rc {r["rc"]}, {rows} rows in {r["s"]} s')


# ---------------------------------------------------------------- E09 one circuit per failure code

def doc_with(parts, labels=()):
    return {'bsc': 1, 'name': 'e09', 'parts': parts, 'wires': [], 'labels': [{'name': n, 'at': a} for n, a in labels], 'probes': []}


@case('circuit', 'E09-one-circuit-per-failure-code')
def e09():
    ng = {'BSPICE_PSPICE': 'off'}
    env_off = dict(ENV)
    env_off.update(ng)
    rows = [
        # name, file, args, expected code, part named in the answer or None
        ('E_NEWTON', fixture('topo_diode_is_huge.bsc'), ['op'], 'E_NEWTON', 'D1', ENV),
        ('E_TIMESTEP', fixture('rc.bsc'), ['tran', '--stop', '1e300'], 'E_TIMESTEP', None, ENV),
        ('E_SINGULAR', fixture('topo_extreme_vals.bsc'), ['tran', '--stop', '1m'], 'E_SINGULAR', None, ENV),
        ('W_CONVERGENCE_AIDS', fixture('topo_extreme_vals.bsc'), ['tran', '--stop', '1m'], 'W_CONVERGENCE_AIDS', None, ENV),
        ('E_PSPICE_MISSING', fixture('encrypted_model.bsc'), ['op'], 'E_PSPICE_MISSING', 'U1', env_off),
        ('E_VSRC_LOOP', fixture('topo_vloop.bsc'), ['op'], 'E_VSRC_LOOP', None, ENV),
        ('E_NO_GROUND', fixture('nognd.bsc'), ['op'], 'E_NO_GROUND', None, ENV),
        ('E_ISRC_OPEN', fixture('topo_icut.bsc'), ['op'], 'E_ISRC_OPEN', None, ENV),
        ('E_MODEL-missing-lib', fixture('missing_lib.bsc'), ['op'], 'E_MODEL', 'U1', ENV),
        ('E_PARSE', os.path.join(TMP, 'cut.bsc'), ['op'], 'E_PARSE', None, ENV),
    ]
    put('cut.bsc', open(fixture('rc.bsc'), encoding='utf-8').read()[:150])
    for name, f, args, code, part, env in rows:
        cid = 'E09-' + name
        begin(cid)
        r = run([args[0], f] + args[1:], timeout=30, env=env, max_rss_mb=1500)
        ds = diags(r)
        hit = [d for d in ds if d.get('code') == code]
        bad = []
        if not hit:
            bad.append(f'no {code} in {sorted(set(d.get("code") for d in ds))}')
        else:
            d = hit[0]
            if not d.get('message') or not d.get('fix'):
                bad.append('message or fix empty')
            if part and part not in d.get('parts', []) and part not in d.get('message', ''):
                bad.append(f'{part} not named')
        bad += sane(r)
        check(cid, not bad, '; '.join(bad) or f'{code} named in {r["s"]} s', bug='D32' if any('digits' in b for b in bad) else None)
    # codes of the catalogue that the engine does not have
    for code in ('E_DC_FALLBACK', 'E_NEWTON_GAP', 'E_MIN', 'E_AIDS', 'E_NUMERIC'):
        cid = 'E09-' + code
        begin(cid)
        check(cid, True, f'{code} has no known planted circuit (the code is absent from the sources or cannot be reached from the CLI)', skip=True)
    # the same planted circuits through the app command (the MCP path): the answer names the same part
    for name, f, args, code, part, env in rows[:1] + rows[4:5] + rows[8:9]:
        cid = 'E09-app-' + name
        begin(cid)
        r = run(['app', '--file', f, 'simulate', 'op'], timeout=40, env=env, max_rss_mb=1500)
        txt = r['out'] + r['err']
        bad = []
        if code not in txt and r['rc'] in (0, None):
            bad.append(f'ran without a {code} diagnostic')
        if part and part not in txt:
            bad.append(f'{part} not named')
        bad += sane(r)
        check(cid, not bad, '; '.join(bad) or 'same part named on the app path')


# ---------------------------------------------------------------- E10 conditioning

@case('circuit', 'E10-conditioning-message')
def e10():
    for i, (a, b) in enumerate([(1e15, 1e-15), (1e12, 1e-12), (1e18, 1e-18)]):
        cid = f'E10-{i + 1}'
        begin(cid)
        d = json.load(open(fixture('topo_extreme_vals.bsc')))
        for p in d['parts']:
            if p['id'] == 'R1':
                p['p']['r'] = a
            if p['id'] == 'R2':
                p['p']['r'] = b
        r = run(['tran', put(f'e10/{i}.bsc', d), '--stop', '1m'], timeout=30, max_rss_mb=1500)
        sing = [x for x in diags(r) if x.get('code') == 'E_SINGULAR']
        wrong = [x for x in sing if 'to ground' in x.get('fix', '') and 'net b' in x.get('fix', '')]
        check(cid, not wrong and not sane(r), f'resistors {a:g} and {b:g}: ' + (f'E_SINGULAR advises "{wrong[0]["fix"][:70]}" for a connected net' if wrong else 'no misleading advice'), bug='D33')


# ---------------------------------------------------------------- E13 huge part counts

@case('big', 'E13-big-ladders')
def e13():
    for n, tag in ((20000, '20k'), (100000, '100k')):
        f = put(f'lad{tag}.bsc', ladder(n))
        begin(f'E13-{tag}-validate')
        r = run(['validate', f], timeout=60, max_rss_mb=2500)
        check(f'E13-{tag}-validate', r['rc'] == 0 and not r['timeout'] and r['s'] < 30, f'{2 * n} parts: rc {r["rc"]}, {r["s"]} s, peak {r["peak_mb"]} MB')
        begin(f'E13-{tag}-op')
        r = run(['op', f], timeout=90, max_rss_mb=3000)
        check(f'E13-{tag}-op', r['rc'] == 0 and not r['timeout'] and r['s'] < 40, f'rc {r["rc"]}, {r["s"]} s, peak {r["peak_mb"]} MB')
        if n == 20000:
            begin('E13-20k-tran-max-step')
            r = run(['tran', f, '--stop', '1m', '--max-step', '10u', '--out', os.path.join(TMP, 'lad10.csv')], timeout=90, max_rss_mb=3000)
            check('E13-20k-tran-max-step', r['rc'] == 0 and not r['timeout'] and r['s'] < 30, f'rc {r["rc"]}, {r["s"]} s, peak {r["peak_mb"]} MB (5.3 s and 0.7 GB measured on 0.7.1)')
            begin('E13-20k-render')
            r = run(['render', f, '--png', os.path.join(TMP, 'lad.png')], timeout=90, max_rss_mb=3000)
            # a picture 200,000 grid units wide is refused with the way out (a smaller --scale), or drawn: never a crash or a hang
            said = 'E_RENDER' in r['out'] and '--scale' in r['out']
            check('E13-20k-render', (r['rc'] == 0 or (r['rc'] == 1 and said)) and not r['timeout'] and r['peak_mb'] < 2000, f'rc {r["rc"]}, {r["s"]} s, peak {r["peak_mb"]} MB' + (', refused and names --scale' if said else ''))
        os.remove(f)


# ---------------------------------------------------------------- F02 and F03 files

@case('files', 'F02-format-version')
def f02():
    """The CLI and the UI (normalizeDoc) must agree which `bsc` values open. The UI accepts the number 1 only."""
    base = json.load(open(fixture('rc.bsc')))
    variants = [('0', 0), ('1', 1), ('2', 2), ('99', 99), ('string-1', '1'), ('missing', None)]
    docs = []
    for name, v in variants:
        d = json.loads(json.dumps(base))
        if v is None:
            d.pop('bsc', None)
        else:
            d['bsc'] = v
        docs.append((name, put(f'f02/{name}.bsc', d)))
    ui = {}
    node = shutil.which('node')
    if node:
        pr = subprocess.run([node, os.path.join(HERE, 'ui_doc.mjs'), 'verdict'] + [p for _, p in docs], capture_output=True, text=True, timeout=120,
                            cwd=os.path.join(REPO, 'ui'), stdin=subprocess.DEVNULL)
        for ln in pr.stdout.splitlines():
            try:
                j = json.loads(ln)
                ui[os.path.basename(j['file'])] = j['ok']
            except Exception:
                pass
    for name, p in docs:
        cid = f'F02-{name}'
        begin(cid)
        r = run(['validate', p], timeout=20)
        cli_ok = r['rc'] == 0 and not any(d.get('severity') == 'Error' for d in diags(r))
        uv = ui.get(os.path.basename(p))
        if uv is None:
            check(cid, True, 'node or the UI module is not available', skip=True)
            continue
        check(cid, cli_ok == uv, f'bsc={name}: CLI validate {"accepts" if cli_ok else "refuses"}, UI {"accepts" if uv else "refuses"}', bug='D31')


@case('files', 'F03-old-release-examples')
def f03():
    """Every example of every release tag validates with this build (0 errors)."""
    tags = subprocess.run(['git', 'tag', '--list', 'betterspice-v*'], cwd=REPO, capture_output=True, text=True, timeout=20).stdout.split()
    if not tags:
        check('F03', True, 'no release tags in this clone', skip=True)
        return
    ndir = os.path.join(TMP, 'f03')
    for tag in tags:
        cid = f'F03-{tag.replace("betterspice-", "")}'
        begin(cid)
        d = os.path.join(ndir, tag)
        os.makedirs(d, exist_ok=True)
        ex = None
        for sub in ('examples', 'ui/public/examples'):
            ar = subprocess.run(['git', 'archive', '--format=tar', tag, sub], cwd=REPO, capture_output=True, timeout=120)
            if ar.returncode == 0 and ar.stdout:
                import tarfile
                tarfile.open(fileobj=io.BytesIO(ar.stdout)).extractall(d, filter='data')
                ex = os.path.join(d, *sub.split('/'))
                break
        if ex is None or not os.path.isdir(ex):
            check(cid, True, f'{tag} has no examples folder', skip=True)
            continue
        n = sum(1 for _, _, fs in os.walk(ex) for x in fs if x.endswith('.bsc'))
        r = run(['validate', ex], timeout=300, max_rss_mb=3000)
        last = [l for l in r['tail'].splitlines() if l.startswith('validated')]
        bad_files = sorted(set(d_.get('file', '?') for d_ in diags(r) if d_.get('severity') == 'Error'))
        check(cid, r['rc'] == 0 and not r['timeout'], f'{n} files: {last[-1] if last else r["out"][-120:]}' + (f'; errors in {", ".join(bad_files[:3])}' if bad_files else ''))
        shutil.rmtree(d, ignore_errors=True)


# ---------------------------------------------------------------- I02 EasyEDA ZIP structure

@case('import', 'I02-epro-zip-structure')
def i02():
    def zip_of(entries, comp=zipfile.ZIP_DEFLATED):
        b = io.BytesIO()
        with zipfile.ZipFile(b, 'w', comp) as z:
            for n, data in entries:
                z.writestr(n, data)
        return b.getvalue()

    escaped = os.path.join(os.path.dirname(TMP), 'escape-edge.txt')
    inner = zip_of([('project.json', '{"x": 1}')])
    crc = bytearray(zip_of([('project.json', '{"a": 1}' * 100)], zipfile.ZIP_STORED))
    crc[crc.find(b'{"a"') + 3] ^= 0xFF   # flip a stored byte: the CRC is wrong
    cases = [
        ('empty-zip', zip_of([])),
        ('zip-slip-name', zip_of([('../../escape-edge.txt', 'x'), ('project.json', '{not json')])),
        ('absolute-name', zip_of([('C:/escape-edge2.txt', 'x'), ('project.json', '{}')])),
        ('nested-zip', zip_of([('project.json', inner), ('inner.epro', inner)])),
        ('5000-entries', zip_of([(f'e{i}.json', '{}') for i in range(5000)])),
        ('stored-not-deflated', zip_of([('project.json', '{"a": 1}')], zipfile.ZIP_STORED)),
        ('wrong-crc', bytes(crc)),
        ('truncated-zip', zip_of([('project.json', 'x' * 5000)])[:-30]),
        ('zip-header-only', b'PK\x03\x04' + b'\x00' * 2000),
        ('long-entry-name', zip_of([('a' * 60000 + '.json', '{}')])),
    ]
    for name, data in cases:
        cid = f'I02-{name}'
        begin(cid)
        f = put(f'i02/{name}.epro', data)
        r = run(['import', f, '--out', os.path.join(TMP, f'i02/{name}.bsc')], timeout=40, max_rss_mb=1000)
        bad = sane(r, max_s=10)
        if r['rc'] not in (0, 1):
            bad.append(f'rc {r["rc"]}')
        if r['rc'] == 1 and 'E_IMPORT' not in (r['out'] + r['err']):
            bad.append('no E_IMPORT code')
        check(cid, not bad, '; '.join(bad) or f'rc {r["rc"]}, {r["s"]} s')
    check('I02-nothing-written-outside', not os.path.exists(escaped) and not os.path.exists('C:/escape-edge2.txt'), 'no entry name wrote a file outside the scratch folder')


# ---------------------------------------------------------------- M02, M04 vendor models

@case('vendor', 'M02-encrypted-without-pspice')
def m02():
    env = dict(ENV)
    env['BSPICE_PSPICE'] = 'off'
    for cmd in (['op'], ['tran', '--stop', '1m'], ['ac', '--source', 'V1']):
        cid = 'M02-' + cmd[0]
        begin(cid)
        r = run([cmd[0], fixture('encrypted_model.bsc')] + cmd[1:], timeout=40, env=env)
        ds = [d for d in diags(r) if d.get('code') == 'E_PSPICE_MISSING']
        txt = ' '.join(d.get('fix', '') + d.get('message', '') for d in ds)
        bad = []
        if not ds:
            bad.append('no E_PSPICE_MISSING')
        elif 'install' not in txt.lower() and 'PSpice' not in txt:
            bad.append('no install help')
        if r['rc'] in (0, None):
            bad.append('ran')
        bad += sane(r)
        check(cid, not bad, '; '.join(bad) or 'E_PSPICE_MISSING with install help')


@case('vendor', 'M01-sampled-vendor-sweep')
def m01():
    """25 models per kind through `bspice models smoke` (a sample that rotates with the ISO week). Needs the BetterSPICE Model library
    (the vendor files), which a plain checkout does not hold: then every model says so and the check is skipped, not passed."""
    import datetime
    y, w, _ = datetime.date.today().isocalendar()
    n = os.environ.get('BS_M01_N', '25')
    out = os.path.join(TMP, 'smoke.json')
    probe = run(['models', 'smoke', '--kind', 'diode', '--n', '3', '--jobs', '1', '--out', os.path.join(TMP, 'probe.json')], timeout=120, cwd=REPO)
    try:
        pr = json.load(open(os.path.join(TMP, 'probe.json'), encoding='utf-8'))['results']
    except Exception:
        pr = []
    missing = [x for x in pr if 'not installed' in x.get('error', '') or 'was not found' in x.get('error', '')]
    if not pr or len(missing) == len(pr):
        check('M01-sampled-vendor-sweep', True, 'the Model library is not installed here (' + (missing[0]['error'][:90] if missing else probe['err'][:90]) + ')', skip=True)
        return
    r = run(['models', 'smoke', '--kind', 'all', '--n', n, '--jobs', '4', '--timeout', '60', '--out', out], timeout=1500, cwd=REPO, max_rss_mb=6000)
    res = json.load(open(out, encoding='utf-8'))['results']
    crash = [x for x in res if x.get('verdict') == 'crash']
    tmo = [x for x in res if x.get('verdict') == 'timeout']
    # an encrypted model says that PSpice was not found: it is not run here
    errs = [x for x in res if x.get('verdict') in ('run', 'error') and x.get('status') in ('works', 'converted') and 'was not found' not in x.get('error', '')]
    off = [x for x in res if x.get('verdict') == 'check']
    bad = []
    if crash:
        bad.append(f'{len(crash)} crashed ({crash[0]["mpn"]})')
    if tmo:
        bad.append(f'{len(tmo)} timed out ({tmo[0]["mpn"]})')
    if errs:
        bad.append(f'{len(errs)} validated models failed to run ({", ".join(x["mpn"] for x in errs[:12])})')
    # switching regulators' transient models placed as an unpowered IC box are a named skip of the bench (smoke.rs skip_reason, F2)
    skips = [x for x in res if x.get('verdict') == 'skip']
    sk = f'; {len(skips)} skipped ({skips[0]["mpn"]}: switching regulator transient model, no DC operating point unpowered)' if skips else ''
    sk += f'; {len(off)} run but miss their expected level ({", ".join(x["mpn"] for x in off[:12])})' if off else ''
    check('M01-sampled-vendor-sweep', not bad, f'{len(res)} models, week {y}{w:02d}: ' + ('; '.join(bad) or 'none crashed or timed out, every validated model ran') + sk)


@case('vendor', 'M04-own-lib-problems')
def m04():
    cases = [
        ('missing-file', 'missing_lib.bsc', 'was not found', 'D05'),
        ('model-not-in-lib', 'model_not_in_lib.bsc', 'no .subckt or .model named', None),
        ('path-outside-folder', 'lib_path_traversal.bsc', 'was not found', None),
        ('self-recursive-subckt', 'self-recursive_subckt.bsc', None, None),
    ]
    # the fixtures name their libs relative to their own folder
    for name, f, text, bug in cases:
        cid = 'M04-' + name
        begin(cid)
        ff = fixture(f)
        r = run(['op', ff], timeout=60, max_rss_mb=1500)
        txt = (r['out'] + r['err']).replace('\\\\', '/')
        bad = sane(r, max_s=60)
        if r['rc'] in (0, None):
            bad.append('ran without an error')
        if text and text not in txt:
            bad.append(f'message lacks "{text}"')
        if r['rc'] == 1 and not [d_ for d_ in diags(r) if d_.get('code') == 'E_MODEL'] and 'bspice' not in txt:
            bad.append('no E_MODEL')
        check(cid, not bad, '; '.join(bad) or f'refused with a reason in {r["s"]} s')
        if name == 'missing-file':
            begin('M04-validate-flags-missing-lib')
            rv = run(['validate', ff], timeout=20)
            err = [x for x in diags(rv) if x.get('severity') == 'Error']
            check('M04-validate-flags-missing-lib', rv['rc'] == 1 and bool(err), f'validate rc {rv["rc"]}, {len(err)} errors', bug='D05')


# ---------------------------------------------------------------- A01 MCP protocol, A03 concurrent edits, A07 estimate

@case('agent', 'A01-mcp-protocol')
def a01():
    m = Mcp()
    try:
        begin('A01-initialize')
        r = m.init()
        check('A01-initialize', bool(r) and 'result' in r, f'{str(r)[:100]}')

        def one(cid, raw, expect):
            begin(cid)
            m.send_raw(raw if isinstance(raw, (bytes, str)) else json.dumps(raw))
            m.send_raw('\n')
            ln = m.recv(20)
            try:
                j = json.loads(ln) if ln else None
            except Exception:
                j = None
            ok = expect(j) if j is not None else (expect is None)
            check(cid, bool(ok) and m.alive(), f'{(ln or "")[:140]}')

        one('A01-not-json', 'this is not json', lambda j: j.get('error', {}).get('code') == -32700)
        one('A01-no-method', {'jsonrpc': '2.0', 'id': 90}, lambda j: 'error' in j and j.get('id') == 90)
        one('A01-unknown-method', {'jsonrpc': '2.0', 'id': 91, 'method': 'no/such'}, lambda j: j.get('error', {}).get('code') == -32601)
        one('A01-unknown-tool', {'jsonrpc': '2.0', 'id': 92, 'method': 'tools/call', 'params': {'name': 'no_such_tool', 'arguments': {}}},
            lambda j: 'error' in j or j.get('result', {}).get('isError'))
        one('A01-wrong-arg-types', {'jsonrpc': '2.0', 'id': 93, 'method': 'tools/call', 'params': {'name': 'simulate', 'arguments': {'analysis': 42}}},
            lambda j: 'error' in j or j.get('result', {}).get('isError'))
        # a notification (no id) gets no answer: the next answer is for the next request
        begin('A01-notification-no-answer')
        m.send({'jsonrpc': '2.0', 'method': 'notifications/whatever'})
        r, ln = m.call('ping')
        check('A01-notification-no-answer', r is not None and r.get('id') == m.n, f'{(ln or "")[:100]}')
        # a notification that carries an id is a request: one answer
        one('A01-id-zero', {'jsonrpc': '2.0', 'id': 0, 'method': 'ping'}, lambda j: j.get('id') == 0)
        # batch array
        begin('A01-batch')
        m.send([{'jsonrpc': '2.0', 'id': 101, 'method': 'ping'}, {'jsonrpc': '2.0', 'id': 102, 'method': 'ping'}])
        ln = m.recv(10) or ''
        n = ln.count('"id":10')
        check('A01-batch', m.alive() and n >= 1, f'{n} answers of the two requests: {ln[:140]}')
        # big line
        begin('A01-8mb-line')
        m.send({'jsonrpc': '2.0', 'id': 103, 'method': 'tools/call', 'params': {'name': 'open_circuit', 'arguments': {'json': 'A' * (8 * MB)}}})
        ln = m.recv(60)
        check('A01-8mb-line', bool(ln) and m.alive() and len(ln) < MB, f'{(ln or "")[:120]}')
        r, ln = m.call('ping')
        check('A01-alive-after-abuse', r is not None and 'result' in r, f'{(ln or "")[:100]}')
        # tools/list
        r, ln = m.call('tools/list')
        n = len(r.get('result', {}).get('tools', [])) if r else 0
        check('A01-tools-list', n >= 30, f'{n} tools')
    finally:
        m.close()
    # stdin closed in the middle of a call: the server ends, no hang
    begin('A01-stdin-closed-mid-call')
    m = Mcp()
    m.init()
    m.send({'jsonrpc': '2.0', 'id': 7, 'method': 'tools/call', 'params': {'name': 'open_circuit', 'arguments': {'path': fixture('rc.bsc')}}})
    m.send_raw('{"jsonrpc":"2.0","id":8,"method":"tools/ca')   # half a line, then the pipe closes
    rc = m.close()
    check('A01-stdin-closed-mid-call', rc is not None and not m.alive(), f'server ended with {rc}')


@case('agent', 'A03-concurrent-edits')
def a03():
    # (a) set_param on 8 different parts, (b) delete 8 different parts, (c) the add of D02 is its own check
    base = rc_circuit()
    for i in range(8):
        base['parts'].append({'id': f'RA{i}', 'type': 'res', 'pins': [[100 + 10 * i, 0], [100 + 10 * i, 4]], 'p': {'r': 1000}})
    begin('A03-set-param')
    lost = conc_edit('a03s', base, lambda i: ['set-param', f'RA{i}', 'r', str(2000 + i)],
                     lambda d, i: any(p['id'] == f'RA{i}' and p.get('p', {}).get('r') == 2000 + i for p in d['parts']), trials=2)
    check('A03-set-param', not lost, '; '.join(lost) or 'every value kept', bug='D02')
    begin('A03-delete')
    lost = conc_edit('a03d', base, lambda i: ['delete', f'RA{i}'], lambda d, i: not any(p['id'] == f'RA{i}' for p in d['parts']), trials=2)
    check('A03-delete', not lost, '; '.join(lost) or 'every delete kept', bug='D02')
    begin('A03-sequential-control')
    f = put('a03/seq.bsc', rc_circuit())
    for i in range(4):
        ops = json.dumps([{'op': 'add', 'part': {'type': 'res', 'id': f'RS{i}', 'pins': [[100 + 10 * i, 0], [100 + 10 * i, 4]], 'p': {'r': 1000}}}])
        run(['app', '--file', f, 'apply', '--ops', ops], timeout=30)
    d = json.load(open(f, encoding='utf-8'))
    check('A03-sequential-control', sum(1 for p in d['parts'] if p['id'].startswith('RS')) == 4, 'four edits one after the other all stay')


@case('agent', 'A07-mcp-estimate')
def a07():
    m = Mcp()
    try:
        m.init()
        r, ln = m.tool('open_circuit', {'path': fixture('sine.bsc'), 'justify': 'edge test fixture, drawn on a grid line'}, timeout=30)
        if not r or r.get('result', {}).get('isError'):
            check('A07-open', False, f'open_circuit refused: {(ln or "")[:160]}')
            return
        begin('A07-mcp-long-transient')
        t0 = time.time()
        peak = [0]
        stop = [False]

        def watch():
            try:
                pp = psutil.Process(m.p.pid)
                while not stop[0]:
                    peak[0] = max(peak[0], pp.memory_info().rss)
                    if peak[0] > 1500 * MB:
                        kill_tree(m.p.pid)
                        return
                    time.sleep(0.05)
            except Exception:
                pass
        import threading
        if psutil:
            threading.Thread(target=watch, daemon=True).start()
        r, ln = m.tool('simulate', {'analysis': 'tran', 'stop': 10}, timeout=25)
        stop[0] = True
        killed = peak[0] > 1500 * MB
        answered = bool(ln) and r is not None
        refused_ = bool(r) and (r.get('result', {}).get('isError') or 'error' in r)
        check('A07-mcp-long-transient', answered and refused_ and not killed,
              f'{round(time.time() - t0, 1)} s, peak {peak[0] // MB} MB, ' + ('answered: ' + (ln or '')[:100] if answered else 'no answer'), bug='D03')
    finally:
        m.close()
    m = Mcp()
    try:
        m.init()
        m.tool('open_circuit', {'path': fixture('sine.bsc'), 'justify': 'edge test fixture, drawn on a grid line'}, timeout=30)
        begin('A07-mcp-1e300')
        r, ln = m.tool('simulate', {'analysis': 'tran', 'stop': 1e300, 'maxStep': 1e-300}, timeout=25)
        check('A07-mcp-1e300', bool(ln) and r is not None and (r.get('result', {}).get('isError') or 'error' in r) and longest_digits(ln) <= 20,
              f'{(ln or "no answer")[:140]}', bug='D32')
    finally:
        m.close()


# ---------------------------------------------------------------- driver

def main():
    argv = sys.argv[1:]
    if not argv or argv[0] not in CASES and argv[0] != '--list':
        print(__doc__)
        return 2
    if argv[0] == '--list' or '--list' in argv:
        for g, cs in CASES.items():
            print(g, [c for c, _ in cs])
        return 0
    group = argv[0]
    only = None
    if '--only' in argv:
        only = set(argv[argv.index('--only') + 1].split(','))
    if B is None:
        check('preflight', False, 'no bspice binary (BSPICE_BIN)')
        return 1
    for cid, fn in CASES[group]:
        if only and not any(cid.startswith(o) for o in only):
            continue
        begin(cid)
        try:
            fn()
        except Exception as e:
            import traceback
            check(cid, False, f'harness error {type(e).__name__}: {e} | ' + traceback.format_exc()[-200:].replace('\n', ' | '))
    rc = finish()
    shutil.rmtree(TMP, ignore_errors=True)
    return rc


if __name__ == '__main__':
    sys.exit(main())
