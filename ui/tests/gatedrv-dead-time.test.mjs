// The gate driver's turn-off delay (tpd_off) and least dead time (dt_min) in the JS engine, the numbers of
// crates/bs-engine/tests/it/ext_ctrl.rs. Run: node --test ui/tests/gatedrv-dead-time.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true, include: [] } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

/** the output levels at the end of a run of `t` seconds */
function levels(hin, lin, p, t) {
  const parts = [['VD', 'vdc', null, { v: 15 }, ['vdd', '0']], ['VB', 'vdc', null, { v: 15 }, ['vb', '0']], ['VH', 'vpulse', null, hin, ['hin', '0']], ['VL', 'vpulse', null, lin, ['lin', '0']],
    ['U1', 'gatedrv', 'half_bridge', p, ['hin', 'lin', 'vdd', '0', 'ho', '0', 'lo', 'vb']], ['RH', 'res', null, { r: 1e4 }, ['ho', '0']], ['RL', 'res', null, { r: 1e4 }, ['lo', '0']]];
  const P = [], L = [];
  parts.forEach(([id, type, variant, q, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, ...(variant ? { variant } : {}), pins, p: q });
    nets.forEach((n, j) => { if (n === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: n, at: pins[j] }); });
  });
  const e = new JsEngine();
  assert.deepEqual(e.load({ bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [] }).filter(x => x.severity === 'error'), []);
  e.advance(t, Math.ceil(t / 5e-9));
  const f = e.frame(), v = n => f.nodeV[f.netOfPoint.get(L.find(l => l.name === n).at.join(','))];
  return [v('ho') > 7.5, v('lo') > 7.5];
}
const edge = (v1, v2) => ({ v1, v2, delay: 1e-6, rise: 1e-10, fall: 1e-10, width: 1e-6, period: 1 });
const P = { tpd: 1e-7, tpd_off: 7e-8, dt_min: 1.5e-7, interlock: 1 };

test('the plain delays when the other output is long off', () => {
  assert.deepEqual(levels(edge(0, 5), edge(0, 0), P, 1.095e-6), [false, false]);
  assert.deepEqual(levels(edge(0, 5), edge(0, 0), P, 1.11e-6), [true, false]);
  assert.deepEqual(levels(edge(0, 5), edge(0, 0), P, 2.065e-6), [true, false]);
  assert.deepEqual(levels(edge(0, 5), edge(0, 0), P, 2.08e-6), [false, false]);
});

test('the least dead time runs from the turn-off of the other output', () => {
  const at = t => levels(edge(0, 5), edge(5, 0), P, t);
  assert.deepEqual(at(1.065e-6), [false, true]);
  assert.deepEqual(at(1.08e-6), [false, false]);
  assert.deepEqual(at(1.215e-6), [false, false]);
  assert.deepEqual(at(1.23e-6), [true, false]);
  assert.deepEqual(at(2.215e-6), [false, false]);
  assert.deepEqual(at(2.23e-6), [false, true]);
});

test('without the options one delay holds for both edges', () => {
  assert.deepEqual(levels(edge(0, 5), edge(5, 0), { tpd: 1e-7 }, 1.095e-6), [false, true]);
  assert.deepEqual(levels(edge(0, 5), edge(5, 0), { tpd: 1e-7 }, 1.11e-6), [true, false]);
});
