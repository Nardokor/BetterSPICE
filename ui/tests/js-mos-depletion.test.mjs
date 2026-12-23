// A MOSFET with a threshold against the direction of its channel in the JS fallback engine: it conducts at 0 V gate and
// is off below the threshold, n and p channel. Reference: the level 1 equations with the 10 ohm load, solved by bisection.
// Run: node --test ui/tests/js-mos-depletion.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false, watch: null }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const VTO = -1.1, KP = 0.4, LAMBDA = 0.01;
const id = (vg, vd) => { const u = vg - VTO; return u <= 0 ? 0 : (vd < u ? KP * (u - vd / 2) * vd : KP / 2 * u * u) * (1 + LAMBDA * vd); };
function reference(vg) {
  let lo = 0, hi = 10;
  for (let k = 0; k < 60; k++) { const m = (lo + hi) / 2; if (id(vg, m) > (10 - m) / 10) hi = m; else lo = m; }
  return (lo + hi) / 2;
}
function drain(sgn, vg) {
  const P = (n, type, pins, p, variant) => ({ id: n, type, pins, p, ...(variant ? { variant } : {}) });
  const e = new JsEngine();
  const d = { bsc: 1, name: 'dep', sim: {}, probes: [], wires: [], labels: [], parts: [
    P('VD', 'vdc', [[0, 0], [0, 8]], { v: 10 * sgn }), P('RD', 'res', [[0, 0], [8, 0]], { r: 10 }), P('VG', 'vdc', [[4, 4], [0, 8]], { v: vg * sgn }),
    P('M1', sgn > 0 ? 'nmos' : 'pmos', [[8, 0], [4, 4], [0, 8]], { vto: VTO * sgn, kp: KP, lambda: LAMBDA, bodyDiode: 1 }, 'power'), P('G1', 'gnd', [[0, 8]], {})] };
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), [], 'JS load');
  e.setDt(1e-6);
  e.advance(1e-4, 60000);
  const f = e.frame();
  return sgn * f.nodeV[f.netOfPoint.get('8,0')];
}

test('a depletion MOSFET is on at 0 V gate and off below its threshold', () => {
  for (const sgn of [1, -1]) for (const vg of [-2, -0.5, 0, 1]) {
    const v = drain(sgn, vg), want = reference(vg);
    assert.ok(Math.abs(v - want) < 2e-3, `sign ${sgn} gate ${vg} V: drain ${v} V, reference ${want} V`);
  }
});
