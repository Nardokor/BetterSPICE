// The JS fallback engine's MOSFET and Newton (beta F17): the level 1 MOSFET of bs-engine semi/mos.rs (ngspice mos1 with the
// bulk junctions, RD from a datasheet Rds(on), the body diode and the gate capacitors) and engine.rs newton's convergence
// test (reltol / vntol / abstol on every unknown, noncon, the parts' current tests). Against the WASM engine where its
// package is there (BSPICE_LIVE_PKG, else ui/src/engine/wasm/pkg; skipped without one), and closed forms.
// Run: node --test ui/tests/js-fallback-f17.test.mjs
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
const { pnjlim } = await vite.ssrLoadModule('/src/engine/js/solver.ts');

const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
const noWasm = wasm ? false : 'no WASM package (BSPICE_LIVE_PKG or ui/src/engine/wasm/pkg)';

const P = (id, type, pins, p, extra = {}) => ({ id, type, pins, p, ...extra });
/** A MOSFET with its drain on RD to VDD and its gate (and the bulk of a 4-pin part) on sources: labels D, G, S, B. */
function mosBench({ type = 'nmos', variant = 'power', mp = {}, vdd = 12, vg = 5, rd = 10, vs = 0, vb = null, start = undefined }) {
  const parts = [
    P('VDD', 'vdc', [[0, 0], [0, 8]], { v: vdd }), P('RD', 'res', [[0, 0], [8, 0]], { r: rd }),
    P('M1', type, vb === null ? [[8, 0], [4, 4], [8, 8]] : [[8, 0], [4, 4], [8, 8], [12, 4]], mp, { variant: vb === null ? variant : '4pin' }),
    P('VG', 'vdc', [[4, 4], [4, 12]], { v: vg }), P('VS', 'vdc', [[8, 8], [8, 12]], { v: vs }), P('G1', 'gnd', [[0, 12]]),
  ];
  if (vb !== null) parts.push(P('VB', 'vdc', [[12, 4], [12, 12]], { v: vb }));
  return { bsc: 1, name: 'mos', sim: { dt: 1e-7, ...(start ? { start } : {}) }, parts, wires: [[0, 8, 0, 12], [0, 12, 4, 12], [4, 12, 8, 12], [8, 12, 12, 12]], labels: [{ name: 'D', at: [8, 0] }, { name: 'G', at: [4, 4] }, { name: 'S', at: [8, 8] }], probes: [] };
}
/** The operating point of both engines: node voltages by label and the drain current (into the drain pin) */
function opBoth(doc) {
  const j = new JsEngine();
  const d = j.load(structuredClone(doc));
  assert.deepEqual(d.filter(x => x.severity === 'error' || x.code === 'W_OP'), []);
  const f = j.frame(), key = l => doc.labels.find(x => x.name === l).at.join(',');
  const mi = doc.parts.findIndex(p => p.id === 'M1');
  const js = { D: f.nodeV[f.netOfPoint.get(key('D'))], id: f.pinI[mi][0] };
  const e = new wasm.Engine(JSON.stringify(doc));
  const fw = e.frame(), nn = e.netNames();
  const w = { D: fw.nodeV[nn.indexOf('D')], id: fw.pinI[mi][0] };
  e.free();
  return { js, w };
}

test('pnjlim has ngspice 3f5 reverse limiting (num.rs pnjlim): a junction going into reverse moves at most to -vold - 1', () => {
  // forward 0.7 V to -10 V: one iteration goes to -1.7 V, then 2 v - 1
  assert.equal(pnjlim(-10, 0.7, 0.02585, 0.6), -1.7);
  assert.equal(pnjlim(-10, -1.7, 0.02585, 0.6), -4.4);
  assert.equal(pnjlim(-3, -1.7, 0.02585, 0.6), -3);
  // the forward branch as before (ln of the overshoot)
  assert.ok(Math.abs(pnjlim(5, 0.6, 0.02585, 0.6) - (0.6 + 0.02585 * Math.log(1 + 4.4 / 0.02585))) < 1e-15);
});

test('MOSFET DC: the JS level 1 model gives the WASM operating point over a gate sweep, both polarities, a 4-pin bulk, Rds(on) and the body diode', { skip: noWasm }, () => {
  const cases = [];
  for (const vg of [0, 1.4, 1.6, 2.5, 3, 4, 6, 10]) cases.push(['nmos power vg ' + vg, mosBench({ mp: { vto: 1.5, kp: 11.4, lambda: 0.01, bodyDiode: 1, cgs: 1.5e-9, cgd: 1.5e-10 }, vg })]);
  for (const vg of [0, -2, -3.5, -6, -10]) cases.push(['pmos power vg ' + vg, mosBench({ type: 'pmos', mp: { vto: -3, kp: 6, lambda: 0.02, bodyDiode: 1, cgs: 1.5e-9, cgd: 2e-10 }, vdd: -12, vg })]);
  // saturation (small RD load, large vds), triode (large RD), the legacy defaults
  cases.push(['nmos saturation', mosBench({ mp: { vto: 2, kp: 0.1 }, variant: undefined, rd: 1, vg: 3 })]);
  cases.push(['nmos triode', mosBench({ mp: { vto: 2, kp: 0.1 }, variant: undefined, rd: 1e4, vg: 8 })]);
  cases.push(['nmos legacy defaults', mosBench({ mp: {}, variant: undefined, rd: 100, vg: 4 })]);
  // the bulk on its own source: body effect off (gamma 0) but the bulk-drain and bulk-source junctions conduct
  cases.push(['nmos 4pin bulk forward', mosBench({ mp: { vto: 2, kp: 0.5, is: 1e-12 }, rd: 1000, vg: 0, vb: 0.6, vs: 0 })]);
  cases.push(['nmos 4pin gamma', mosBench({ mp: { vto: 1, kp: 0.2, gamma: 0.5, phi: 0.7 }, rd: 100, vg: 3, vb: -2 })]);
  // Rds(on) from the datasheet: KP kept, RD takes the rest (internal drain'), datasheet.rs mosfet
  cases.push(['nmos rdson with kp (RD internal node)', mosBench({ mp: { vto: 2, kp: 20, rdson: 0.05, vgs_rds: 10 }, rd: 1, vg: 10 })]);
  cases.push(['nmos rdson solving kp', mosBench({ mp: { vto: 2, rdson: 0.05, vgs_rds: 10 }, rd: 1, vg: 10, variant: undefined })]);
  // drain below source: the body diode conducts (vds < 0, the mode swap)
  cases.push(['nmos body diode forward', mosBench({ mp: { vto: 3, kp: 8, bodyDiode: 1 }, vdd: -5, rd: 10, vg: 0 })]);
  cases.push(['nmos reverse conduction with the channel on', mosBench({ mp: { vto: 3, kp: 8, bodyDiode: 1 }, vdd: -5, rd: 10, vg: 10 })]);
  let worst = 0, at = '';
  for (const [name, doc] of cases) {
    const { js, w } = opBoth(doc);
    const dv = Math.abs(js.D - w.D), di = Math.abs(js.id - w.id) / Math.max(Math.abs(w.id), 1e-9);
    if (dv > worst) { worst = dv; at = name; }
    // the same equations solved to Newton's tolerance: within 1 uV (vntol) plus 1e-6 of the voltage, the drain current within
    // 1e-5 (the model before F17: 0.099 V apart with gamma, 17 mV with Rds(on), 0.26 mV on the body diode, the off-state
    // drain current 1.2 % off without the bulk junctions' leakage)
    assert.ok(dv <= 1e-6 + 1e-6 * Math.abs(w.D), `${name}: V(D) JS ${js.D} WASM ${w.D}`);
    assert.ok(di <= 1e-5 || Math.abs(js.id - w.id) < 1e-10, `${name}: Id JS ${js.id} WASM ${w.id}`);
  }
  assert.ok(worst < 1e-6, `worst ${worst} at ${at}`);
});

/** A gate pulse through 10 ohm into a power MOSFET (cgs 1.5 nF, cgd 150 pF) switching 12 V across 10 ohm: every accepted
 *  step of each engine to `stop`, with V(D) and V(G) */
function edgeDoc() {
  return {
    bsc: 1, name: 'edge', sim: { dt: 2e-8 },
    parts: [
      P('VDD', 'vdc', [[0, 0], [0, 8]], { v: 12 }), P('RD', 'res', [[0, 0], [8, 0]], { r: 10 }),
      P('M1', 'nmos', [[8, 0], [4, 4], [8, 8]], { vto: 3, kp: 8, lambda: 0.01, bodyDiode: 1, cgs: 1.5e-9, cgd: 1.5e-10 }, { variant: 'power' }),
      P('RG', 'res', [[4, 4], [-4, 4]], { r: 10 }),
      P('VP', 'vpulse', [[-4, 4], [-4, 8]], { v1: 0, v2: 10, delay: 1e-6, rise: 2e-8, fall: 2e-8, width: 2e-6, period: 5e-6 }),
      P('G1', 'gnd', [[8, 8]]),
    ],
    wires: [[0, 8, 8, 8], [-4, 8, 0, 8]], labels: [{ name: 'D', at: [8, 0] }, { name: 'G', at: [4, 4] }], probes: [],
  };
}
function jsSteps(doc, stop) {
  const e = new JsEngine();
  e.load(structuredClone(doc)); e.setDt(doc.sim.dt);
  const kd = doc.labels[0].at.join(','), kg = doc.labels[1].at.join(',');
  const row = () => { const f = e.frame(); return [f.t, f.nodeV[f.netOfPoint.get(kd)], f.nodeV[f.netOfPoint.get(kg)]]; };
  const out = [row()];
  e.onStep = () => out.push(row());
  while (out[out.length - 1][0] < stop) { const r = e.advance(doc.sim.dt, 60000); assert.ok(!r.halted, JSON.stringify(r.diags)); }
  return out;
}
function wasmSteps(doc, stop) {
  const e = new wasm.Engine(JSON.stringify(doc));
  e.setDt(doc.sim.dt);
  const nn = e.netNames(), kd = nn.indexOf('D'), kg = nn.indexOf('G');
  e.setSampler(Int32Array.from([kd, kg]), new Uint32Array(0), 1e-300);
  const f0 = e.frame(), out = [[f0.t, f0.nodeV[kd], f0.nodeV[kg]]];
  while (out[out.length - 1][0] < stop) {
    e.advance(doc.sim.dt, 1e9);
    const n = e.sampledLen(), b = new Float64Array(n); e.takeSamples(b);
    for (let j = 0; j < n; j += 3) out.push([b[j], b[j + 1], b[j + 2]]);
  }
  e.free();
  return out;
}
/** the times V(D) crosses `lvl` (linear between steps) */
const crossings = (tr, lvl) => { const o = []; for (let k = 1; k < tr.length; k++) { const a = tr[k - 1][1] - lvl, b = tr[k][1] - lvl; if (a * b < 0) o.push(tr[k - 1][0] + (tr[k][0] - tr[k - 1][0]) * a / (a - b)); } return o; };

test('MOSFET switching edge: the JS engine turns the drain on and off where the WASM engine does (Miller plateau through 10 ohm)', { skip: noWasm }, () => {
  const doc = edgeDoc(), stop = 1.2e-5;
  const j = jsSteps(doc, stop), w = wasmSteps(doc, stop);
  const cj = crossings(j, 6), cw = crossings(w, 6);
  assert.equal(cj.length, cw.length, `edges ${cj.length} vs ${cw.length}`);
  assert.ok(cw.length >= 4, `${cw.length} edges`);
  // the drain crosses 6 V on the turn-on and turn-off edges within 1 ps of WASM (the edges take about 20 ns)
  for (let k = 0; k < cw.length; k++) assert.ok(Math.abs(cj[k] - cw[k]) < 1e-12, `edge ${k}: JS ${cj[k]} WASM ${cw[k]}`);
  // the plateau: V(G) at the drain's half-way crossing of the first turn-on, the saturation gate voltage of the 0.6 A the
  // load takes there (3 + sqrt(2 Id / (kp (1 + lambda vds))) = 3.376 V) plus what the Miller current Cgd dV(D)/dt adds
  const at = (tr, t) => { let k = tr.findIndex(r => r[0] >= t); return tr[k - 1][2] + (tr[k][2] - tr[k - 1][2]) * (t - tr[k - 1][0]) / (tr[k][0] - tr[k - 1][0]); };
  const vp = 3 + Math.sqrt(2 * 0.6 / (8 * 1.06));
  assert.ok(at(w, cw[0]) > vp && at(w, cw[0]) < vp + 0.2, `WASM plateau ${at(w, cw[0])} vs ${vp}`);
  // (the model before F17: 2.8e-5 V apart)
  assert.ok(Math.abs(at(j, cj[0]) - at(w, cw[0])) < 1e-6, `plateau JS ${at(j, cj[0])} WASM ${at(w, cw[0])}`);
  // V(D) at WASM's step times within 1 uV of WASM's (the model before F17: 2.3 mV, its own Newton test and no bulk junctions)
  const vAt = (tr, t) => { let lo = 0, hi = tr.length - 1; while (hi - lo > 1) { const m = (lo + hi) >> 1; if (tr[m][0] <= t) lo = m; else hi = m; } const a = tr[lo], b = tr[hi]; return b[0] === a[0] ? a[1] : a[1] + (b[1] - a[1]) * (t - a[0]) / (b[0] - a[0]); };
  let worst = 0;
  for (const r of w) if (r[0] <= j[j.length - 1][0]) worst = Math.max(worst, Math.abs(vAt(j, r[0]) - r[1]));
  assert.ok(worst < 1e-6, `V(D) worst ${worst} V apart`);
});

/** Every accepted step time of each engine on an example, to `stop` (WASM: its sampler at every step) */
function stepTimes(file, stop) {
  const doc = JSON.parse(fs.readFileSync(path.join(here, '..', '..', file), 'utf8'));
  // the live view's Exact step (tools/qa/live docTimes): the circuit step, at most the timebase / 200
  const dt = Math.min(doc.sim.dt, doc.sim.speed / 200);
  const j = new JsEngine(); j.load(structuredClone(doc)); j.setDt(dt);
  const tj = [0]; j.onStep = () => tj.push(j.frame().t);
  while (tj[tj.length - 1] < stop) { const r = j.advance(50 * dt, 60000); assert.ok(!r.halted, JSON.stringify(r.diags)); }
  const e = new wasm.Engine(JSON.stringify(doc)); e.setDt(dt);
  e.setSampler(Int32Array.from([0]), new Uint32Array(0), 1e-300);
  const tw = [e.frame().t];
  while (tw[tw.length - 1] < stop) { e.advance(50 * dt, 1e9); const n = e.sampledLen(), b = new Float64Array(n); e.takeSamples(b); for (let k = 0; k < n; k += 2) tw.push(b[k]); }
  e.free();
  return { tj, tw, rejected: j.rejected };
}
test('Newton and integration states as engine.rs: the BJT Schmitt trigger, the PWM dimmer, the SEPIC, the synchronous boost and the tracking ADC take the WASM engine\'s steps', { skip: noWasm }, () => {
  // the same accepted steps to 1e-6 of their time: the Newton failures at 20 to 25 iterations (h / 8) and the truncation
  // rejections at the same points. Before F17 the Schmitt trigger parted at its first regenerative edge (step 428), the
  // dimmer where Rust's Newton gave up at 20 iterations and the JS one converged in 27, the SEPIC at its second step.
  // The synchronous boost starts at rest (CC has an ic): its NOR gate starts high as engine.rs uic_start's accept at 0 V
  // gives it (it started low, the gate drive 5 V apart); the tracking ADC's controller outputs follow ctrl.rs's 10 ns edge
  // (they jumped).
  for (const [f, stop] of [['examples/transistor-amplifiers/bjt-schmitt-trigger.bsc', 4e-3], ['examples/led-drivers/led-pwm-dimmer-comparator-triangle.bsc', 2e-2], ['examples/switching-converters/sepic.bsc', 2e-4],
    ['examples/discrete-switching-regulators/boost-synchronous-dead-time-gates.bsc', 4e-4], ['examples/discrete-data-converters/tracking-adc-up-down-counter.bsc', 5e-4]]) {
    const { tj, tw } = stepTimes(f, stop);
    const n = tw.filter(t => t <= stop).length;
    assert.ok(tj.length >= n, `${f}: ${tj.length} JS steps, ${n} WASM`);
    for (let k = 0; k < n; k++) assert.ok(Math.abs(tj[k] - tw[k]) <= 1e-6 * tw[k], `${f}: step ${k} at ${tj[k]} in JS, ${tw[k]} in WASM`);
  }
});

test('inductor as a branch (passive.rs Ind) and a capacitor ESR as a resistor to an internal node: closed forms', () => {
  // 1 V through 10 ohm into 1 mH (dcr 1 ohm): i = 1 / 11 (1 - exp(-t 11 / L)); the inductor current is a branch unknown
  const P2 = (id, type, pins, p) => ({ id, type, pins, p });
  const rl = { bsc: 1, name: 'rl', sim: { start: 'rest', dt: 1e-6 }, parts: [P2('V1', 'vdc', [[0, 0], [0, 4]], { v: 1 }), P2('R1', 'res', [[0, 0], [4, 0]], { r: 10 }), P2('L1', 'ind', [[4, 0], [4, 4]], { l: 1e-3, dcr: 1 }), P2('G1', 'gnd', [[0, 4]])], wires: [[0, 4, 4, 4]], labels: [{ name: 'OUT', at: [4, 0] }], probes: [] };
  const e = new JsEngine(); e.load(structuredClone(rl)); e.setDt(1e-6);
  let worst = 0;
  e.onStep = () => { const f = e.frame(), t = f.t, i = f.pinI[2][0], ex = (1 - Math.exp(-t * 11 / 1e-3)) / 11; worst = Math.max(worst, Math.abs(i - ex)); };
  while (e.frame().t < 5e-4) e.advance(1e-5, 60000);
  assert.ok(worst < 1e-3 / 11, `RL current ${worst} A from the closed form`);
  // 1 V step through 1 kohm into 1 uF with a 100 ohm ESR: the jump at t = 0+ is 100 / 1100 V, then 1 - (1000 / 1100) exp(-t / 1.1 ms)
  const rc = { bsc: 1, name: 'rc', sim: { start: 'rest', dt: 1e-5 }, parts: [P2('V1', 'vdc', [[0, 0], [0, 4]], { v: 1 }), P2('R1', 'res', [[0, 0], [4, 0]], { r: 1000 }), P2('C1', 'cap', [[4, 0], [4, 4]], { c: 1e-6, esr: 100 }), P2('G1', 'gnd', [[0, 4]])], wires: [[0, 4, 4, 4]], labels: [{ name: 'OUT', at: [4, 0] }], probes: [] };
  const c = new JsEngine(); c.load(structuredClone(rc)); c.setDt(1e-5);
  let w2 = 0;
  c.onStep = () => { const f = c.frame(), t = f.t, v = f.nodeV[f.netOfPoint.get('4,0')]; if (t > 2e-5) w2 = Math.max(w2, Math.abs(v - (1 - (1000 / 1100) * Math.exp(-t / 1.1e-3)))); };
  while (c.frame().t < 5e-3) c.advance(1e-4, 60000);
  assert.ok(w2 < 0.015, `RC with ESR ${w2} V from the closed form`);
});
