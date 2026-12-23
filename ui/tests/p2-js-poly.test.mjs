// The JS fallback engine runs POLY sources (E, G, F, H with `poly`, one to four controls) with the numbers the Rust engine gives
// in crates/bs-engine/tests/p2_poly.rs. Self-heating is not in the JS engine (docs/DEVICES.md, Junction self-heating).
// Run: node --test ui/tests/p2-js-poly.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

function doc(parts) {
  const P = [], L = [];
  parts.forEach(([id, type, variant, p, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, ...(variant ? { variant } : {}), pins, p });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  return { bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [] };
}
function settle(d) {
  const e = new JsEngine();
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  e.advance(0.01, 5000);
  const f = e.frame();
  return Object.fromEntries(d.labels.map(l => [l.name, f.nodeV[f.netOfPoint.get(l.at.join(','))]]));
}
const near = (a, b, t = 1e-6) => assert.ok(Math.abs(a - b) < t, `${a} vs ${b}`);

test('E: one control, quadratic', () => {
  near(settle(doc([['V1', 'vdc', null, { v: 3 }, ['C', '0']], ['E1', 'vcvs', null, { poly: '0 2 0.5' }, ['O', '0', 'C', '0']], ['RL', 'res', null, { r: 1000 }, ['O', '0']]])).O, 10.5);
});

test('E: two controls in ngspice term order', () => {
  const [x1, x2] = [1.5, -0.5];
  const want = 1 + 2 * x1 + 3 * x2 + 4 * x1 * x1 + 5 * x1 * x2 + 6 * x2 * x2 + 7 * x1 ** 3 + 8 * x1 * x1 * x2 + 9 * x1 * x2 * x2 + 10 * x2 ** 3;
  const v = settle(doc([['V1', 'vdc', null, { v: 1.5 }, ['A', '0']], ['V2', 'vdc', null, { v: -0.5 }, ['B', '0']],
    ['E1', 'vcvs', 'poly2', { poly: '1 2 3 4 5 6 7 8 9 10' }, ['O', '0', 'A', '0', 'B', '0']], ['RL', 'res', null, { r: 1000 }, ['O', '0']]])).O;
  near(v, want);
});

test('G with three controls, H and F', () => {
  const [a, b, c] = [2, 3, 5];
  near(settle(doc([['V1', 'vdc', null, { v: 2 }, ['A', '0']], ['V2', 'vdc', null, { v: 3 }, ['B', '0']], ['V3', 'vdc', null, { v: 5 }, ['C', '0']],
    ['G1', 'vccs', 'poly3', { poly: '0 0 0 0 1 2 3 4 5 6' }, ['0', 'O', 'A', '0', 'B', '0', 'C', '0']], ['RL', 'res', null, { r: 1 }, ['O', '0']]])).O,
  a * a + 2 * a * b + 3 * a * c + 4 * b * b + 5 * b * c + 6 * c * c);
  near(settle(doc([['V1', 'vdc', null, { v: 2 }, ['S', '0']], ['R1', 'res', null, { r: 1000 }, ['S', 'M']], ['H1', 'ccvs', null, { poly: '0 1000 50000' }, ['O', '0', 'M', '0']], ['RL', 'res', null, { r: 1000 }, ['O', '0']]])).O, 2.2);
  near(settle(doc([['V1', 'vdc', null, { v: 2 }, ['S', '0']], ['R1', 'res', null, { r: 1000 }, ['S', 'M']], ['F1', 'cccs', null, { poly: '0 3 1000' }, ['0', 'O', 'M', '0']], ['RL', 'res', null, { r: 1 }, ['O', '0']]])).O, 0.01);
});

test('a squarer in the loop converges', () => {
  near(settle(doc([['V1', 'vdc', null, { v: 5 }, ['C', '0']], ['E1', 'vcvs', null, { poly: '0 0 0.1' }, ['O', '0', 'C', '0']], ['RL', 'res', null, { r: 1000 }, ['O', '0']]])).O, 2.5);
});

test('self-heating of a regulator with a tempco (reg, vref and op-amp only), against the fixed point worked by hand', () => {
  // vset 3.3 V with 2000 ppm/K around 25 C from 9 V into 20 ohm, Rth 40 K/W: vo = 3.3 (1 + 2e-3 (Tj - 25)), Tj = 25 + 40 P, P = (9 - vo) vo / 20
  let vo = 3.3;
  const kl = 20 / 21;
  for (let k = 0; k < 200; k++) vo = 3.3 * (1 + 2e-3 * (40 * ((9 - vo) * vo / 20))) * kl;
  const run = extra => {
    const d = doc([['V1', 'vdc', null, { v: 9 }, ['IN', '0']], ['U1', 'reg', null, { kind: 'ldo', vset: 3.3, vdo: 0.3, rout: 1, tc: 2000, tnom: 25, ...extra }, ['IN', 'OUT', '0']], ['RL', 'res', null, { r: 20 }, ['OUT', '0']]]);
    const e = new JsEngine();
    assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
    e.advance(0.05, 5000);
    const f = e.frame();
    return { v: f.nodeV[f.netOfPoint.get(d.labels.find(l => l.name === 'OUT').at.join(','))], f };
  };
  const hot = run({ rth_ja: 40, tamb: 25 });
  assert.ok(Math.abs(hot.v - vo) < 5e-3, `${hot.v} vs ${vo}`);
  assert.ok(Math.abs(run({ temp: 25 }).v - 3.3 * kl) < 1e-3);
  assert.ok(hot.v > run({ temp: 25 }).v + 0.05);
});
