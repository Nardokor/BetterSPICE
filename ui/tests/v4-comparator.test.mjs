// V4: the JS fallback's comparator is ics.rs's: an open-drain output crosses its middle when the push-pull output would (half
// way through the edge), whatever the pull-up, and the tpd_od curve (new in this engine) is read at the overdrive the input
// reaches since the crossing (the LM393 datasheet's 0.35 us at 100 mV, TI SLCS005AH figure 7-3). With a WASM package
// (BSPICE_LIVE_PKG) the JS crossings equal the WASM ones.
// Run: node --test ui/tests/v4-comparator.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}

function doc(p, rp) {
  const parts = [['VCC', 'vdc', { v: 5 }, ['VCC', '0']], ['VIN', 'vpulse', { v1: 2.6, v2: 2.4, delay: 1e-5, rise: 1e-9, fall: 1e-9, width: 2e-5, period: 4e-5 }, ['INP', '0']],
    ['VREF', 'vdc', { v: 2.5 }, ['INN', '0']], ['U1', 'comparator', p, ['INP', 'INN', 'OUT', 'VCC', '0']], ['RP', 'res', { r: rp }, ['OUT', 'VCC']]];
  const P = [], L = [];
  parts.forEach(([id, type, pp, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, pins, p: pp });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  return { bsc: 1, name: 'cmp', parts: P, wires: [], labels: L, probes: [], sim: { dt: 5e-9 } };
}
/** the first falling crossing of 2.5 V after 10 us, less 10 us (every accepted step) */
function jsCross(d) {
  const e = new JsEngine();
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  const at = d.labels.find(l => l.name === 'OUT').at.join(',');
  const t = [], v = [];
  const grab = () => { const f = e.frame(); t.push(f.t); v.push(f.nodeV[f.netOfPoint.get(at)]); };
  grab();
  if ('onStep' in e) e.onStep = grab;
  let acc = 0;
  while (t[t.length - 1] < 1.2e-5) { acc += 1e-7; const r = e.advance(acc, 1e6); acc -= r.simTime; assert.ok(!r.halted); grab(); }
  for (let k = 1; k < t.length; k++) if (t[k] > 1e-5 && v[k - 1] > 2.5 && v[k] <= 2.5) return t[k - 1] + (2.5 - v[k - 1]) / (v[k] - v[k - 1]) * (t[k] - t[k - 1]) - 1e-5;
  return NaN;
}
function wasmCross(d) {
  const w = wasm.tran(JSON.stringify(d), 2e-5, 5e-9);
  const s = w.series.find(x => x.name === 'V(OUT)').values, t = w.t;
  for (let k = 1; k < t.length; k++) if (t[k] > 1e-5 && s[k - 1] > 2.5 && s[k] <= 2.5) return t[k - 1] + (2.5 - s[k - 1]) / (s[k] - s[k - 1]) * (t[k] - t[k - 1]) - 1e-5;
  return NaN;
}

test('an open-drain output crosses its middle when the push-pull output does', () => {
  for (const rp of [1e3, 5e3, 100e3]) {
    const od = jsCross(doc({ tpd: 1e-6, opendrain: 1 }, rp)), pp = jsCross(doc({ tpd: 1e-6 }, rp));
    assert.ok(Math.abs(pp - 0.5e-6) < 2e-8, `push-pull ${pp} with ${rp} ohm`);
    assert.ok(Math.abs(od - pp) < 0.02 * pp, `open drain ${od} s, push-pull ${pp} s, pull-up ${rp} ohm`);
  }
});

test('tpd_od is read at the overdrive the input reaches (LM393 datasheet points)', () => {
  const p = { tpd: 1e-7, tpd_f: 3e-8, opendrain: 1, tpd_od: [[0.005, 7.75e-7], [0.02, 5.05e-7], [0.1, 3.35e-7]] };
  const t = jsCross(doc(p, 5000));
  assert.ok(Math.abs(t - 3.5e-7) < 1.5e-8, `${t} s (datasheet 0.35 us)`);
});

test('JS = WASM on both', { skip: wasm ? false : 'no WASM package' }, () => {
  for (const p of [{ tpd: 1e-6, opendrain: 1 }, { tpd: 1e-7, tpd_f: 3e-8, opendrain: 1, tpd_od: [[0.005, 7.75e-7], [0.02, 5.05e-7], [0.1, 3.35e-7]] }]) {
    const d = doc(p, 5000);
    const j = jsCross(d), w = wasmCross(d);
    assert.ok(Math.abs(j - w) < 1.5e-8, `JS ${j} s, WASM ${w} s`);
  }
});
