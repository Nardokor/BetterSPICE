// A capacitor edited while the live view runs keeps its voltage, an inductor keeps its current (JS fallback engine;
// the Rust engines are covered by crates/bs-engine/tests/live_keep.rs).
// Run: node --test ui/tests/live-keep.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const rc = (p = {}) => ({
  bsc: 1, name: 't', wires: [], probes: [],
  labels: [{ name: 'in', at: [0, 0] }, { name: 'in', at: [4, 0] }, { name: 'out', at: [8, 0] }, { name: 'out', at: [12, 0] }, { name: '0', at: [0, 4] }, { name: '0', at: [12, 4] }],
  parts: [
    { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } },
    { id: 'G', type: 'gnd', pins: [[0, 4]] },
    { id: 'R1', type: 'res', pins: [[4, 0], [8, 0]], p: { r: 1000 } },
    { id: 'C1', type: 'cap', pins: [[12, 0], [12, 4]], p: { c: 1e-6, ...p } },
  ],
});
const rl = (p = {}) => ({
  bsc: 1, name: 't', wires: [], probes: [],
  labels: [{ name: 'in', at: [0, 0] }, { name: 'in', at: [4, 0] }, { name: 'out', at: [8, 0] }, { name: 'out', at: [12, 0] }, { name: '0', at: [0, 4] }, { name: '0', at: [12, 4] }],
  parts: [
    { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } },
    { id: 'G', type: 'gnd', pins: [[0, 4]] },
    { id: 'R1', type: 'res', pins: [[4, 0], [8, 0]], p: { r: 10 } },
    { id: 'L1', type: 'ind', pins: [[12, 0], [12, 4]], p: { l: 1e-2, ...p } },
  ],
});
const volt = (e, name) => { const f = e.frame(); return f.nodeV[f.netOfPoint.get(name === 'out' ? '12,0' : '4,0')]; };

function runTo(doc, t) {
  const e = new JsEngine();
  assert.deepEqual(e.load(doc).filter(x => x.severity === 'error'), []);
  e.setDt?.(1e-5);
  while (e.frame().t < t) e.advance(1e-4, 5000);
  return e;
}

test('JS engine: a capacitor keeps its voltage when C is edited', () => {
  // from rest: the JS engine starts at the operating point like the WASM one (D13), where C1 is already at 5 V
  const e = runTo({ ...rc(), sim: { start: 'rest' } }, 2.6e-3);
  const before = volt(e, 'out');
  assert.ok(before > 4.4 && before < 4.8, String(before));
  assert.equal(e.setParam('C1', 'c', 0.5e-6), null);
  e.advance(1e-5, 5000);
  assert.ok(Math.abs(volt(e, 'out') - before) < 0.1, `${before} -> ${volt(e, 'out')}`);
});

test('JS engine: a capacitor with ic keeps its voltage (setParam no longer reseeds it)', () => {
  const e = runTo(rc({ ic: 0 }), 2.6e-3);
  const before = volt(e, 'out');
  assert.ok(before > 4.4, String(before));
  assert.equal(e.setParam('C1', 'c', 0.5e-6), null);
  e.advance(1e-5, 5000);
  assert.ok(Math.abs(volt(e, 'out') - before) < 0.1, `${before} -> ${volt(e, 'out')}`);
});

test('JS engine: an inductor with ic keeps its current when L is edited', () => {
  const e = runTo(rl({ ic: 0 }), 6e-4);
  const cur = () => (volt(e, 'in') - volt(e, 'out')) / 10;
  const before = cur();
  assert.ok(before > 0.1, String(before));
  assert.equal(e.setParam('L1', 'l', 0.5e-2), null);
  e.advance(1e-5, 5000);
  assert.ok(Math.abs(cur() - before) < 0.03 * before, `${before} -> ${cur()}`);
});
