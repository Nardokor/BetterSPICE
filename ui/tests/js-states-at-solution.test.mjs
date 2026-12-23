// The JS fallback engine's integration states of a converged non-linear transient solve against a closed form
// (engine.rs load_states_at_solution, 7651e9c6f; the Rust twin is crates/bs-engine/tests/it/states_at_solution.rs).
// A current step I into C parallel to a diode (no series resistance, no capacitance of its own):
// C dV/dt = I - Is (exp(V / a) - 1), a = n Vt. With u = exp(-V / a) the equation is linear,
// du/dt = -(I + Is) u / (a C) + Is / (a C), so from V(0) = 0: u(t) = u_inf + (1 - u_inf) exp(-(I + Is) t / (a C)),
// u_inf = Is / (I + Is), V = -a ln u. The source's 1 ps rise at t = 0 leaves u within 1e-12 of this.
// Taken at the iterate of the last Newton load (the way before 7651e9c6f) the JS engine measured 4.27e-6 V off at
// 1 us steps and 4.31e-8 V at 0.1 us; at the solution 5.6e-7 V and 6.1e-9 V, 100 times better per decade of the step
// (the trapezoidal rule's second order). The engine before the commit fails the two bounds below.
// The second test pins the operating point's states for a diode with a diffusion charge. It has no before-fail on the
// JS side (the old path already recomputed the charge from the solution: 4.1e-12 V off either way), so it guards the
// invariant for a future state that is recorded by a load instead.
// Run: node --test ui/tests/js-states-at-solution.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false, watch: null }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const VT = 1.38064852e-23 / 1.6021766208e-19 * 300.15;
const IS = 1e-14, C = 1e-6, I = 1e-3;
/** the closed form V(t) of the current step into C parallel to the diode, from V(0) = 0 */
function exact(t) {
  const ui = IS / (I + IS);
  const u = ui + (1 - ui) * Math.exp(-(I + IS) * Math.max(0, t) / (VT * C));
  return -VT * Math.log(u);
}
const P = (id, type, pins, p) => ({ id, type, pins, p });

/** Every accepted step of the JS engine on `d` to `stop`, as [t, V(label)] (the label's net voltage). */
function run(d, stop, maxStep) {
  const e = new JsEngine();
  const diags = e.load(structuredClone(d));
  assert.deepEqual(diags.filter(x => x.severity === 'error'), [], 'JS load');
  e.setDt(maxStep);
  const key = d.labels[0].at.join(',');
  const row = () => { const f = e.frame(); return [f.t, f.nodeV[f.netOfPoint.get(key)]]; };
  const out = [row()];
  e.onStep = () => out.push(row());
  while (e.frame().t < stop) {
    const r = e.advance(maxStep, 60000);
    assert.ok(!r.halted, JSON.stringify(r.diags));
  }
  assert.ok(out[out.length - 1][0] >= stop, `the run reached ${out[out.length - 1][0]}, asked for ${stop}`);
  return out;
}

test('a current step into C parallel to a diode follows the closed form: the states of each converged step are the solution\'s', () => {
  // ifunc square from 0 to 1 mA, 1 ps edges, high for 5 ms: the DC point is 0 V and the step starts at t = 0
  const d = {
    bsc: 1, name: 'csdiode', sim: { dt: 1e-6, start: 'rest' }, wires: [], probes: [], labels: [{ name: 'V', at: [0, 0] }],
    parts: [
      P('I1', 'ifunc', [[0, 0], [2, 0]], { wave: 'square', freq: 100, ipp: 1e-3, rise: 1e-12, fall: 1e-12 }),
      P('C1', 'cap', [[0, 0], [2, 0]], { c: 1e-6 }),
      P('D1', 'diode', [[0, 0], [2, 0]], { is: 1e-14, n: 1 }),
      P('G1', 'gnd', [[2, 0]], {}),
    ],
  };
  const worst = maxStep => {
    const rows = run(d, 2e-3, maxStep);
    let w = 0, at = 0;
    for (const [t, v] of rows) { const err = Math.abs(v - exact(t)); if (err > w) { w = err; at = t; } }
    assert.ok(rows.length > 2e-3 / maxStep * 0.9, `${rows.length} accepted points at max step ${maxStep}`);
    return [w, at];
  };
  // 4.27e-6 V and 4.31e-8 V off when the states came from the last Newton load's iterate; 5.6e-7 V and 6.1e-9 V at
  // the solution (the Rust twin's measured numbers are the same)
  const [w1, t1] = worst(1e-6), [w2, t2] = worst(1e-7);
  assert.ok(w1 < 1.5e-6, `1 us steps: ${w1.toExponential(3)} V off at ${t1} s`);
  assert.ok(w2 < 1.5e-8, `0.1 us steps: ${w2.toExponential(3)} V off at ${t2} s`);
  assert.ok(w1 / w2 > 50, `second order: ${w1.toExponential(3)} V at 1 us, ${w2.toExponential(3)} V at 0.1 us`);
});

test('a DC circuit with a diode\'s 1 us diffusion charge stays at its operating point', () => {
  // 5 V through 1 kOhm into a diode with tt = 1 us (about 170 uF of small-signal capacitance at 4.3 mA): the reference
  // is the root of (5 - v) / 1 kOhm = Is (exp(v / Vt) - 1), found by bisection
  const d = {
    bsc: 1, name: 'charged-diode', sim: { dt: 1e-6 }, wires: [], probes: [], labels: [{ name: 'V', at: [4, 0] }],
    parts: [
      P('V1', 'vdc', [[0, 0], [0, 4]], { v: 5 }),
      P('R1', 'res', [[0, 0], [4, 0]], { r: 1000 }),
      P('D1', 'diode', [[4, 0], [4, 4]], { is: 1e-14, n: 1, tt: 1e-6 }),
      P('G1', 'gnd', [[0, 4]], {}), P('G2', 'gnd', [[4, 4]], {}),
    ],
  };
  let lo = 0, hi = 1;
  for (let k = 0; k < 200; k++) { const v = 0.5 * (lo + hi); if ((5 - v) / 1000 > IS * (Math.exp(v / VT) - 1)) lo = v; else hi = v; }
  const root = 0.5 * (lo + hi);
  const rows = run(d, 1e-3, 1e-6);
  let worst = 0, at = 0;
  for (const [t, v] of rows) { const err = Math.abs(v - root); if (err > worst) { worst = err; at = t; } }
  assert.ok(rows.length > 900, `${rows.length} accepted points`);
  assert.ok(worst < 1e-9, `V(d) ${worst.toExponential(3)} V off its operating point ${root.toFixed(9)} V at ${at} s`);
});
