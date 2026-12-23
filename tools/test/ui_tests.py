#!/usr/bin/env python3
"""Run ui/tests/*.test.mjs through `node --test` from a list in ui-tests.json.

  python tools/test/ui_tests.py quick     every file except the heavy ones and the sharded one
  python tools/test/ui_tests.py heavy     only the heavy files (calc-*, h1-fuzz, examples-text, tran-all-big)
  python tools/test/ui_tests.py all       every file except the sharded one (those run as shards: H1_SHARD=k/6)
  python tools/test/ui_tests.py shard k/n   the sharded file, shard k of n
Skipped tests (t.skip) show up as "skipped" in the node summary and are counted as skips by run_tier.py.

The WASM package (ui/src/engine/wasm/pkg, or the folder in BSPICE_LIVE_PKG) is what about 230 parity tests compare the
JS engine with. When it is missing this script builds it (scripts/build-wasm.ps1, or build-wasm.sh off Windows). If the
build is not possible it stops with exit code 2 and says so, because those tests would otherwise skip and the run would
look green. BS_ALLOW_NO_WASM=1 lets a developer run without the package (the skips are announced); BS_REQUIRE_ALL=1
(set by run_tier.py in every tier) overrides that and counts any skipped node test as a failure.
"""
import fnmatch, json, os, re, shutil, subprocess, sys

# node prints UTF-8: a file or pipe gets the PC's own code page unless told otherwise, and the first check mark then stops the run
for s in (sys.stdout, sys.stderr):
    s.reconfigure(encoding='utf-8', errors='replace')

HERE = os.path.dirname(os.path.abspath(__file__))
UI = os.path.abspath(os.path.join(HERE, '..', '..', 'ui'))


def switch_on(name):
    return os.environ.get(name, '').strip().lower() not in ('', '0', 'false')


def pkg_dir():
    return os.environ.get('BSPICE_LIVE_PKG') or os.path.join(UI, 'src', 'engine', 'wasm', 'pkg')


def have_pkg():
    return os.path.isfile(os.path.join(pkg_dir(), 'bs_wasm_bg.wasm'))


def ensure_pkg():
    """Make sure the WASM package exists: build it, or stop loudly. Returns when the tests may run."""
    if have_pkg():
        return
    root = os.path.abspath(os.path.join(UI, '..'))
    if os.environ.get('BSPICE_LIVE_PKG'):
        build = None  # a package folder named by hand is never built into
    elif os.name == 'nt':
        shell = shutil.which('pwsh') or shutil.which('powershell')
        build = [shell, '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', os.path.join(root, 'scripts', 'build-wasm.ps1')] if shell else None
    else:
        build = ['bash', os.path.join(root, 'scripts', 'build-wasm.sh')]
    if build and not switch_on('BS_ALLOW_NO_WASM'):
        print(f'ui_tests: WASM package missing at {pkg_dir()}; building it ({os.path.basename(build[-1])})', flush=True)
        rc = subprocess.run(build, cwd=root, stdin=subprocess.DEVNULL).returncode
        if rc == 0 and have_pkg():
            return
        print(f'ui_tests: the WASM build failed (exit {rc})', flush=True)
    msg = (f'WASM package missing: {os.path.join(pkg_dir(), "bs_wasm_bg.wasm")} is not there. About 230 parity tests compare the JS engine '
           'with it and would SKIP. Build it with scripts/build-wasm.ps1 (or build-wasm.sh), or set BSPICE_LIVE_PKG to a built package.')
    if switch_on('BS_ALLOW_NO_WASM') and not switch_on('BS_REQUIRE_ALL'):
        print('ui_tests: SKIPPING WASM PARITY TESTS (BS_ALLOW_NO_WASM=1): ' + msg, flush=True)
        return
    print('ui_tests: FAIL: ' + msg, file=sys.stderr, flush=True)
    raise SystemExit(2)


def run_node(cmd, env):
    """Run node --test, pass its output through, and return (exit code, skipped count from its summary)."""
    p = subprocess.Popen(cmd, cwd=UI, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         text=True, encoding='utf-8', errors='replace')
    skipped = 0
    for line in p.stdout:
        sys.stdout.write(line)
        m = re.match(r'^(?:#|ℹ) skipped (\d+)\s*$', line)
        if m:
            skipped = int(m.group(1))
    sys.stdout.flush()
    return p.wait(), skipped


def main():
    cfg = json.load(open(os.path.join(HERE, 'ui-tests.json'), encoding='utf-8'))
    mode = sys.argv[1] if len(sys.argv) > 1 else 'quick'
    env = dict(os.environ)
    allf = sorted(f for f in os.listdir(os.path.join(UI, 'tests')) if f.endswith('.test.mjs'))
    sharded = [f for f in allf if f[:-len('.test.mjs')] in cfg['sharded']]
    heavy = [f for f in allf if any(fnmatch.fnmatch(f[:-len('.test.mjs')], p) for p in cfg['heavy']) and f not in sharded]
    if mode == 'quick':
        files = [f for f in allf if f not in sharded and f not in heavy]
    elif mode == 'heavy':
        files = heavy
    elif mode == 'all':
        files = [f for f in allf if f not in sharded]
    elif mode == 'shard':
        files = sharded
        env['H1_SHARD'] = sys.argv[2]
    else:
        raise SystemExit('mode: quick | heavy | all | shard k/n')
    ensure_pkg()
    conc = os.environ.get('BS_UI_CONC', '6')
    cmd = ['node', '--test', f'--test-concurrency={conc}'] + [os.path.join('tests', f) for f in files]
    print(f'ui_tests {mode}: {len(files)} files, concurrency {conc}', flush=True)
    rc, skipped = run_node(cmd, env)
    if rc == 0 and skipped and switch_on('BS_REQUIRE_ALL'):
        print(f'ui_tests: FAIL: BS_REQUIRE_ALL=1 and {skipped} node test(s) were skipped; a skip counts as a failure', file=sys.stderr, flush=True)
        return 1
    return rc


if __name__ == '__main__':
    sys.exit(main())
