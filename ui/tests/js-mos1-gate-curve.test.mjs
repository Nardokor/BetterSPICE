// The JS fallback engine's level 1 MOSFET with the VDMOS gate-drain curve (cgdmin, cgdmax, a) and rg, against the
// reference of its Rust twin (crates/bs-engine/tests/it/mos1_gate_curve.rs): the gate charges through 1 kOhm with the
// channel off and the drain at 6 V, C(v) dv/dt = (10 - v) / R integrated with RK4 from the curve itself.
// Run: node --test ui/tests/js-mos1-gate-curve.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false, watch: null }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const CMIN = 2e-11, CMAX = 1e-9, A = 0.7, CGS = 5e-10, R = 1000, TS = [2e-7, 5e-7, 1e-6, 1.5e-6, 3e-6];
const s = (CMAX - CMIN) / (1 + Math.PI / 2);
const cgd = v => s * (v > 0 ? Math.tanh(A * v) : Math.atan(A * v)) + CMAX - s;
function exact() {
  const f = v => (10 - v) / (R * (CGS + cgd(v - 6))), h = 1e-10, out = [];
  let t = 0, v = 0;
  for (const want of TS) {
    for (; t < want - h / 2; t += h) { const k1 = f(v), k2 = f(v + h / 2 * k1), k3 = f(v + h / 2 * k2), k4 = f(v + h * k3); v += h / 6 * (k1 + 2 * k2 + 2 * k3 + k4); }
    out.push(v);
  }
  return out;
}
/** The gate pin's voltage at each time of TS. */
function run(sgn, rext, extra = {}) {
  const P = (id, type, pins, p) => ({ id, type, pins, p });
  const d = {
    bsc: 1, name: 'curve', sim: {}, probes: [], wires: [],
    parts: [
      P('VG', 'vpulse', [[0, 0], [0, 8]], { v1: 0, v2: 10 * sgn, delay: 0, rise: 1e-12, fall: 1e-12, width: 1e-5, period: 1 }),
      P('RG', 'res', [[0, 0], [8, 0]], { r: rext }),
      P('M1', sgn > 0 ? 'nmos' : 'pmos', [[16, 0], [8, 0], [0, 8]], { vto: 100 * sgn, kp: 1, cgs: CGS, cgdmin: CMIN, cgdmax: CMAX, a: A, ...extra }),
      P('VD', 'vdc', [[16, 0], [0, 8]], { v: 6 * sgn }), P('G1', 'gnd', [[0, 8]], {}),
    ],
    labels: [{ name: 'G', at: [8, 0] }],
  };
  const e = new JsEngine();
  assert.deepEqual(e.load(structuredClone(d)).filter(x => x.severity === 'error'), [], 'JS load');
  e.setDt(2e-9);
  const pts = [];
  e.onStep = () => { const f = e.frame(); pts.push([f.t, f.nodeV[f.netOfPoint.get('8,0')]]); };
  while (e.frame().t < 3.1e-6) assert.ok(!e.advance(1e-7, 60000).halted);
  return TS.map(t => { const k = pts.findIndex(p => p[0] >= t), [a, b] = [pts[k - 1], pts[k]]; return sgn * (a[1] + (b[1] - a[1]) * (t - a[0]) / (b[0] - a[0])); });
}

test('the gate charges along the curve, n and p channel', () => {
  const want = exact();
  for (const sgn of [1, -1]) run(sgn, R).forEach((v, k) => assert.ok(Math.abs(v - want[k]) < 1e-3, `sign ${sgn} t ${TS[k]}: ${v} V, reference ${want[k]} V`));
});

test('rg is in series with the capacitances', () => {
  const want = exact();
  run(1, R / 2, { rg: 500 }).forEach((v, k) => { const pin = (10 + want[k]) / 2; assert.ok(Math.abs(v - pin) < 1e-3, `t ${TS[k]}: ${v} V, reference ${pin} V`); });
});

test('charge and capacitance in one call are the two calls bit for bit', async () => {
  const { cgdCharge, chargeAndCap, devcap } = await vite.ssrLoadModule('/src/engine/js/cgdCurve.ts');
  for (const [cmin, cmax, a] of [[5.666e-11, 2.284e-9, 0.5012], [7.249e-11, 1.09e-9, 25.12], [0, 1.826e-9, 0.4299], [1.5e-10, 1.5e-10, 1]]) {
    for (let i = -20000; i <= 20000; i++) {
      const v = i * 0.0123457, [q, c] = chargeAndCap(v, cmin, cmax, a);
      if (q !== cgdCharge(v, 0, cmin, cmax, a) || c !== 2 * devcap(v, cmin, cmax, a, 0)[1]) assert.fail(`${cmin} ${cmax} ${a} at ${v} V`);
    }
  }
});
