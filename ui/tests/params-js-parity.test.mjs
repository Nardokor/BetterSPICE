// The JS fallback engine (ui/src/engine/js/devices.ts) honours the datasheet keys of passives and sources with the same
// numbers the Rust engine gives in crates/bs-engine/tests/params_passive.rs (hand calculations, ODE solutions).
// Run: node --test ui/tests/params-js-parity.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

/** parts: [id, type, params, [net names]]; every pin has its own grid point and a label, net "0" gets a ground */
function doc(parts) {
  const P = [], L = [];
  parts.forEach(([id, type, p, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, pins, p });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  // from rest: the charge-ups below start at 0 V (the JS engine starts at the operating point otherwise, D13)
  return { bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [], sim: { dt: 1e-8, method: 'be', start: 'rest' } };
}
function make(d) {
  const e = new JsEngine();
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  const v = name => { const f = e.frame(); const l = d.labels.find(l => l.name === name); return f.nodeV[f.netOfPoint.get(l.at.join(','))]; };
  return { e, v };
}
const run = (d, t, name) => { const m = make(d); m.e.advance(t, 60000); return m.v(name); };
const close = (a, b, tol, what) => assert.ok(Math.abs(a - b) <= tol, `${what}: ${a} vs ${b}`);

test('resistor temperature coefficient', () => {
  const r1 = 2000 * (1 + 3e-3 * 58 + 1e-6 * 58 * 58);
  const v = run(doc([['V1', 'vdc', { v: 5 }, ['A', '0']], ['R1', 'res', { r: 2000, tc1: 3e-3, tc2: 1e-6, temp: 85 }, ['A', 'B']], ['R2', 'res', { r: 1000 }, ['B', '0']]]), 1e-6, 'B');
  close(v, 5 * 1000 / (r1 + 1000), 1e-6, 'divider');
});

test('resistor voltage coefficient (Newton)', () => {
  const f = v1 => v1 + 1000 * v1 / (1000 * (1 + 0.01 * v1 + 1e-4 * v1 * v1)) - 10;
  let lo = 0, hi = 10;
  for (let k = 0; k < 80; k++) { const m = 0.5 * (lo + hi); if (f(m) > 0) hi = m; else lo = m; }
  const v = run(doc([['V1', 'vdc', { v: 10 }, ['A', '0']], ['R1', 'res', { r: 1000, vc1: 0.01, vc2: 1e-4 }, ['A', 'B']], ['R2', 'res', { r: 1000 }, ['B', '0']]]), 1e-6, 'B');
  close(10 - v, lo, 1e-6, 'voltage across R1');
});

test('resistor with ESL and parallel capacitance is a plain resistor at DC', () => {
  const v = run(doc([['V1', 'vdc', { v: 5 }, ['A', '0']], ['R1', 'res', { r: 1000, esl: 1e-6, cp: 1e-12 }, ['A', 'B']], ['R2', 'res', { r: 1000 }, ['B', '0']]]), 2e-5, 'B');
  close(v, 2.5, 1e-4, 'divider');
});

test('capacitor leakage, tempco, bias curve', () => {
  // leak: 5 V behind 1 k into 1 nF with 1 k leakage: 2.5 V once settled (tau 0.5 us)
  const pulse = (c) => doc([['V1', 'vdc', { v: 5 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', 'B']], ['C1', 'cap', c, ['B', '0']]]);
  close(run(pulse({ c: 1e-9, rleak: 1000 }), 5e-5, 'B'), 2.5, 1e-3, 'leak divider');
  // the leakage sits across the capacitor proper, after the ESR (as passive_x.rs CapX): 5 V over 1 k + 1 k ESR + 1 k leak
  close(run(pulse({ c: 1e-9, rleak: 1000, esr: 1000 }), 5e-5, 'B'), 5 * 2 / 3, 1e-3, 'leak behind the ESR');
  close(run(pulse({ c: 1e-9, rleak: 1000, esr: 1000, esl: 1e-9 }), 5e-5, 'B'), 5 * 2 / 3, 1e-3, 'leak behind ESL and ESR');
  // tempco: tau = 1k * 1 nF (1 + tc1 dT + tc2 dT^2)
  const tau = 1e-6 * (1 + -750e-6 * 100 + 1e-7 * 1e4);
  close(run(pulse({ c: 1e-9, tc1: -750e-6, tc2: 1e-7, temp: 125, tnom: 25 }), 1e-6, 'B'), 5 * (1 - Math.exp(-1e-6 / tau)), 0.02, 'tempco charge');
  // bias curve: the capacitance falls with the voltage; ODE dv/dt = (5 - v) / (R C ratio(v))
  const bias = [[0, 1], [2, 0.8], [5, 0.4]];
  const ratio = x => { x = Math.abs(x); if (x >= 5) return 0.4; return x <= 2 ? 1 + (0.8 - 1) * x / 2 : 0.8 + (0.4 - 0.8) * (x - 2) / 3; };
  let v = 0; const h = 1e-10; const T = 2e-6;
  for (let t = 0; t < T; t += h) { const f = u => (5 - u) / (1000 * 1e-9 * ratio(u)); const k1 = f(v), k2 = f(v + h / 2 * k1), k3 = f(v + h / 2 * k2), k4 = f(v + h * k3); v += h / 6 * (k1 + 2 * k2 + 2 * k3 + k4); }
  close(run(pulse({ c: 1e-9, cbias: bias }), T, 'B'), v, 0.03, 'bias curve charge-up');
});

test('ceramic dc_bias, trimmer, inductor isat (DEVICES_EXT B1 closed forms, beta W1-02 / W1-03 / W1-04)', () => {
  const rk4 = (f, y, T, h) => { for (let t = 0; t < T; t += h) { const k1 = f(y), k2 = f(y + h / 2 * k1), k3 = f(y + h / 2 * k2), k4 = f(y + h * k3); y += h / 6 * (k1 + 2 * k2 + 2 * k3 + k4); } return y; };
  // started at rest (every node at 0 V), not at the operating point, so the charge-up is the ODE's from 0
  const rest = d => { d.sim.start = 'rest'; return d; };
  const rc = c => rest(doc([['V1', 'vdc', { v: 40 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', 'B']], ['C1', 'cap', c, ['B', '0']]]));
  // C(v) = c (1 - 0.5 (v / 50)^2): dv/dt = (40 - v) / (R C(v))
  const T = 1e-6;
  const v = rk4(u => (40 - u) / (1000 * 1e-9 * (1 - 0.5 * (u / 50) ** 2)), 0, T, 1e-10);
  close(run(rc({ c: 1e-9, dc_bias: 0.5, vrated: 50 }), T, 'B'), v, 0.1, 'dc_bias charge-up');
  // trimmer: C = cmin + pos (cmax - cmin) = 1 nF + 0.25 * 2 nF = 1.5 nF replaces c
  const tau = 1000 * 1.5e-9;
  const cell = (variant, p) => { const d = rc(p); d.parts.find(x => x.id === 'C1').variant = variant; return d; };
  close(run(cell('trimmer', { c: 1e-6, cmin: 1e-9, cmax: 3e-9, pos: 0.25 }), 1e-6, 'B'), 40 * (1 - Math.exp(-1e-6 / tau)), 0.2, 'trimmer charge-up');
  // isat: L(i) = l / (1 + (i / isat)^2), di/dt = (5 - 2 i) / L(i)
  const rl = rest(doc([['V1', 'vdc', { v: 5 }, ['A', '0']], ['R1', 'res', { r: 2 }, ['A', 'B']], ['L1', 'ind', { l: 1e-4, isat: 1 }, ['B', '0']]]));
  const TL = 3e-5;
  const i = rk4(u => (5 - 2 * u) * (1 + u * u) / 1e-4, 0, TL, 1e-9);
  close(run(rl, TL, 'B'), 5 - 2 * i, 0.05, 'isat current');
});

test('inductor saturation curve, SRF, parallel R', () => {
  const rl = l => doc([['V1', 'vdc', { v: 5 }, ['A', '0']], ['R1', 'res', { r: 2 }, ['A', 'B']], ['L1', 'ind', l, ['B', '0']]]);
  const sat = [[0, 1], [1, 0.9], [2, 0.5], [3, 0.15]];
  const ratio = x => { x = Math.abs(x); if (x >= 3) return 0.15; for (let k = 1; k < sat.length; k++) if (x <= sat[k][0]) return sat[k - 1][1] + (sat[k][1] - sat[k - 1][1]) * (x - sat[k - 1][0]) / (sat[k][0] - sat[k - 1][0]); return 1; };
  let i = 0; const h = 1e-9; const T = 5e-5;
  for (let t = 0; t < T; t += h) { const f = u => (5 - 2 * u) / (1e-4 * ratio(u)); const k1 = f(i), k2 = f(i + h / 2 * k1), k3 = f(i + h / 2 * k2), k4 = f(i + h * k3); i += h / 6 * (k1 + 2 * k2 + 2 * k3 + k4); }
  // node B = 5 - 2 i
  close(run(rl({ l: 1e-4, lisat: sat }), T, 'B'), 5 - 2 * i, 0.05, 'saturating inductor current');
  // tempco: L (1 + tc1 dT): tau = L (1 + 5e-4 * 100) / R
  const tau = 1e-4 * 1.05 / 2;
  close(run(rl({ l: 1e-4, tc1: 5e-4, temp: 127 }), 5e-5, 'B'), 5 - 2 * 2.5 * (1 - Math.exp(-5e-5 / tau)), 0.02, 'tempco');
  // parallel R across an inductor: at DC the inductor shorts it (no change); rp present must not break the run
  close(run(rl({ l: 1e-4, rp: 1e4, srf: 2e7 }), 5e-3, 'B'), 0, 1e-3, 'rp and srf settle to the short');
});

test('sources: damping, series and parallel resistance', () => {
  const d = doc([['V1', 'vsin', { amp: 2, freq: 100, offset: 1, delay: 1e-3, theta: 50 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', '0']]]);
  const m = make(d); m.e.advance(4.5e-3, 60000);
  const t = 4.5e-3;
  close(m.v('A'), 1 + 2 * Math.exp(-50 * (t - 1e-3)) * Math.sin(2 * Math.PI * 100 * (t - 1e-3)), 5e-3, 'damped sine');
  close(run(doc([['V1', 'vdc', { v: 5, rs: 1000 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', '0']]]), 1e-6, 'A'), 2.5, 1e-6, 'rs');
  close(run(doc([['I1', 'idc', { i: 1e-3, rp: 1000 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', '0']]]), 1e-6, 'A'), 0.5, 1e-6, 'rp');
});

test('editing a datasheet key while running rebuilds the part and keeps the circuit running', () => {
  const d = doc([['V1', 'vdc', { v: 5 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', 'B']], ['C1', 'cap', { c: 1e-9 }, ['B', '0']]]);
  const m = make(d);
  m.e.advance(2e-6, 60000);
  const before = m.v('B');
  const diag = m.e.setParam('C1', 'cbias', [[0, 1], [10, 0.5]]);
  assert.equal(diag, null);
  m.e.advance(1e-6, 60000);
  assert.ok(m.v('B') > before - 1e-9 && m.v('B') <= 5 + 1e-9, `${before} -> ${m.v('B')}`);
});

test('EXP, SFFM and AM waveforms and controlled-source limits', () => {
  const two = Math.PI * 2;
  const T = 2.5e-3;
  const e = doc([['V1', 'vsin', { wave: 'exp', v1: 1, v2: 5, td1: 1e-3, tau1: 1e-3, td2: 4e-3, tau2: 2e-3 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', '0']]]);
  // at the time the engine reached (its last step may end a little past T, as the Rust live engine's does)
  { const me = make(e); me.e.advance(T, 60000); const tt = me.e.frame().t; close(me.v('A'), 1 + 4 * (1 - Math.exp(-(tt - 1e-3) / 1e-3)), 1e-6, 'EXP'); }
  const s = doc([['V1', 'vsin', { wave: 'sffm', offset: 1, amp: 2, freq: 5000, mdi: 3, fs: 500 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', '0']]]);
  const t = 1.23e-4;
  close(run(s, t, 'A'), 1 + 2 * Math.sin(two * 5000 * t + 3 * Math.sin(two * 500 * t)), 5e-3, 'SFFM');
  const a = doc([['V1', 'vsin', { wave: 'am', amp: 2, oc: 1.5, fm: 500, freq: 5000, delay: 2e-4 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', '0']]]);
  close(run(a, 7.5e-4, 'A'), 2 * (1.5 + Math.sin(two * 500 * 5.5e-4)) * Math.sin(two * 5000 * 5.5e-4), 5e-3, 'AM');
  const lim = vin => run(doc([['V1', 'vdc', { v: vin }, ['A', '0']], ['E1', 'vcvs', { gain: 10, vmin: -3, vmax: 5 }, ['B', '0', 'A', '0']], ['R1', 'res', { r: 1000 }, ['B', '0']]]), 1e-6, 'B');
  close(lim(0.2), 2, 1e-6, 'E in range'); close(lim(1), 5, 1e-6, 'E upper limit'); close(lim(-1), -3, 1e-6, 'E lower limit');
  const lg = vin => run(doc([['V1', 'vdc', { v: vin }, ['A', '0']], ['G1', 'vccs', { gm: 1e-3, imin: -1e-3, imax: 2e-3 }, ['0', 'B', 'A', '0']], ['R1', 'res', { r: 1000 }, ['B', '0']]]), 1e-6, 'B');
  close(lg(0.5), 0.5, 1e-6, 'G in range'); close(lg(5), 2, 1e-6, 'G upper limit'); close(lg(-5), -1, 1e-6, 'G lower limit');
});

test('LED Vf helper, MOSFET Rds(on) helper and the battery curve in the JS engine', () => {
  const VT = 0.025852;
  const led = p => run(doc([['I1', 'idc', { i: 0.02 }, ['A', '0']], ['D1', 'led', p, ['A', '0']]]), 1e-6, 'A');
  close(led({ vf: 1.9, if_test: 0.02 }), 1.9, 2e-3, 'LED at Vf');
  const iv = [[2.4478, 1e-3], [2.5385, 3e-3], [2.6212, 1e-2], [2.7253, 3e-2], [2.8095, 6e-2]];
  close(led({ rs: 2, iv }), 2.6212 + (0.02 - 0.01) / (0.03 - 0.01) * (2.7253 - 2.6212), 0.03, 'LED on its IV curve');
  const mos = p => run(doc([['V1', 'vdc', { v: 10 }, ['G', '0']], ['I1', 'idc', { i: -1 }, ['0', 'D']], ['M1', 'nmos', p, ['D', 'G', '0']]]), 1e-6, 'D');
  // beta = 1 / (0.05 (10 - 3)); 1 A: vds from beta vds (vgst - vds/2) (1 + lambda vds) = 1
  const beta = 1 / (0.05 * 7);
  let lo = 0, hi = 7;
  for (let k = 0; k < 100; k++) { const m = (lo + hi) / 2; if (beta * m * (7 - m / 2) * 1.01 ** 0 * (1 + 0.01 * m) > 1) hi = m; else lo = m; }
  close(mos({ vto: 3, rdson: 0.05 }), lo, 2e-3, 'Rds(on) helper');
  const b = (o) => run(doc([['B1', 'battery', o, ['A', '0']]]), 1e-6, 'A');
  const bat = (p) => { const d = doc([['B1', 'battery', p, ['A', '0']]]); d.parts[0].variant = 'liion'; return run(d, 1e-6, 'A'); };
  close(bat({ soc: 0.5 }), 3.79, 1e-6, 'chemistry table');
  close(bat({ soc: 0.5, ocv: [[0, 3.0], [1, 4.0]] }), 3.5, 1e-6, 'own curve');
  void b; void VT;
});

test('generic diode Vf and leakage helpers in the JS engine', () => {
  const d = p => run(doc([['I1', 'idc', { i: 0.01 }, ['A', '0']], ['D1', 'diode', p, ['A', '0']]]), 1e-6, 'A');
  close(d({ vf: 0.7, n: 1.1 }), 0.7, 2e-3, 'diode at Vf');
  const r = doc([['V1', 'vdc', { v: -10 }, ['S', '0']], ['R1', 'res', { r: 1000 }, ['S', 'A']], ['D1', 'diode', { ir: 1e-6 }, ['A', '0']]]);
  const m = make(r); m.e.advance(1e-6, 60000);
  close((m.v('S') - m.v('A')) / 1000, -1e-6, 2e-8, 'reverse leakage');
});
