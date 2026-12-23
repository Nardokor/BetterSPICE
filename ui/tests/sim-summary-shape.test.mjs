// One shape for the simulate summary with a window connected (ui/src/agent/simSummary.ts, on the WASM engine) and the
// headless one (crates/bs-cli/src/mcp.rs): the same circuit, op, ac and tran, against the shape file the Rust test
// crates/bs-cli/tests/sim_summary.rs writes and checks. Needs the WASM package (BSPICE_LIVE_PKG, else
// ui/src/engine/wasm/pkg, built with the net map's netPins); skipped without one.
// Run: node --test ui/tests/sim-summary-shape.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.join(here, '..', '..');
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { simSummary } = await vite.ssrLoadModule('/src/agent/simSummary.ts');

const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}

const fixtures = path.join(root, 'crates', 'bs-cli', 'tests', 'fixtures');
const json = fs.readFileSync(path.join(fixtures, 'sim-summary-rc.bsc'), 'utf8');
const want = JSON.parse(fs.readFileSync(path.join(fixtures, 'sim-summary-shape.json'), 'utf8'));

/** The Rust test's shape: every object by its keys, each leaf by its JSON type; netNames and note keep their values. */
function shape(v, key = '') {
  if (key === 'netNames' || key === 'note') return v;
  if (v === null || v === undefined) return 'null';
  if (Array.isArray(v) || ArrayBuffer.isView(v)) return 'array';
  if (typeof v === 'number') return Number.isFinite(v) ? 'number' : 'null';
  if (typeof v === 'string') return 'string';
  if (typeof v === 'boolean') return 'bool';
  return Object.fromEntries(Object.keys(v).sort().map(k => [k, shape(v[k], k)]));
}
const sorted = (v) => (v && typeof v === 'object' && !Array.isArray(v) ? Object.fromEntries(Object.keys(v).sort().map(k => [k, sorted(v[k])])) : v);

test('the window summary has the headless shape', { skip: !wasm && 'no WASM package' }, () => {
  const netPins = wasm.netMap(json).netPins;
  assert.ok(netPins && Object.keys(netPins).length, 'the net map names the unlabelled nets by their pins');
  const runs = {
    op: { r: wasm.op(json), o: {} },
    ac: { r: wasm.ac(json, 'V1', 10, 1e6, 20), o: {} },
    tran: { r: wasm.tran(json, 5e-3, 1e-5), o: { stop: 5e-3, ownStop: 0.01 } },
  };
  for (const [name, { r, o }] of Object.entries(runs)) {
    const got = shape(simSummary({ ...r, analysis: name }, { ...o, netPins }));
    assert.deepEqual(sorted(got), sorted(want[name]), `${name}: the window summary left the shared shape`);
  }
});
