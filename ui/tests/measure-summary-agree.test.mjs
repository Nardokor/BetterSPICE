// The window's agent tools on one circuit (the Sallen-Key 1 kHz example, on the WASM engine), as the headless test
// crates/bs-cli/tests/sallen_key_agent.rs: the summary's -3 dB point is the bw3db measurement's, allPass is never true
// on missing values, and `at` reads an AC sweep. Needs the WASM package (BSPICE_LIVE_PKG, else ui/src/engine/wasm/pkg).
// Run: node --test ui/tests/measure-summary-agree.test.mjs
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
const M = await vite.ssrLoadModule('/src/panels/measure/measure.ts');

const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
const json = fs.readFileSync(path.join(root, 'examples', 'filters', 'sallen-key-low-pass.bsc'), 'utf8');
const acData = (r) => ({ kind: 'ac', f: Array.from(r.f), series: r.series.map(s => ({ name: s.name, magDb: Array.from(s.mag_db), phaseDeg: Array.from(s.phase_deg) })) });

test('the summary -3 dB point is the bw3db measurement', { skip: !wasm && 'no WASM package' }, () => {
  const r = wasm.ac(json, 'V1', 10, 1e6, 20);
  const f3 = simSummary({ ...r, analysis: 'ac' }).measurements['V(VOUT)'].f3dB;
  const bw = M.evalMeasure({ name: 'bw', kind: 'bw3db', signal: 'V(VOUT)' }, acData(r)).value;
  assert.ok(Math.abs(f3 / bw - 1) < 1e-9, `summary f3dB ${f3} Hz, measure bw3db ${bw} Hz`);
});

test('allPass is never true on missing values', () => {
  const none = [{ name: 'a', kind: 'bw3db', value: null, unit: 'Hz', pass: null }, { name: 'b', kind: 'ugf', value: null, unit: 'Hz', pass: null }];
  assert.notEqual(M.allPassOf(none), true);
  assert.notEqual(M.allPassOf([{ name: 'a', kind: 'bw3db', value: 995, unit: 'Hz', pass: null }, none[1]]), true);
  assert.equal(M.allPassOf([{ name: 'a', kind: 'bw3db', value: 995, unit: 'Hz', pass: true }]), true);
  assert.equal(M.allPassOf([{ name: 'a', kind: 'bw3db', value: 995, unit: 'Hz', pass: false }]), false);
});

test('at reads the gain and phase of an AC sweep', { skip: !wasm && 'no WASM package' }, () => {
  const d = acData(wasm.ac(json, 'V1', 10, 1e6, 20));
  const at = M.evalMeasure({ name: 'at', kind: 'at', signal: 'V(VOUT)', at: 1000 }, d);
  const g = M.evalMeasure({ name: 'g', kind: 'gain', signal: 'V(VOUT)', at: 1000 }, d);
  const p = M.evalMeasure({ name: 'p', kind: 'phase', signal: 'V(VOUT)', at: 1000 }, d);
  assert.equal(typeof at.value, 'number', JSON.stringify(at));
  assert.equal(at.value, g.value);
  assert.equal(at.unit, 'dB');
  assert.equal(at.phase, p.value);
});
