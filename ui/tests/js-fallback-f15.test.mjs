// The JS fallback engine's step control (beta F15): the truncation-error estimate of engine.rs lte_step (ngspice CKTterr)
// with its accept / reject rule, growth (at most 2x) and order choice, the trapezoidal ringing guard's Gear-2 window, and
// the parts ported from the Rust engine (the ideal transmission line, the ldo, the dc motor). Closed forms, and the WASM
// engine's own steps where its package is there (BSPICE_LIVE_PKG, else ui/src/engine/wasm/pkg; skipped without one).
// Run: node --test ui/tests/js-fallback-f15.test.mjs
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

// the WASM engine, when a package is there
const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
const noWasm = wasm ? false : 'no WASM package (BSPICE_LIVE_PKG or ui/src/engine/wasm/pkg)';

const P = (id, type, pins, p, extra = {}) => ({ id, type, pins, p, ...extra });
/** RC: 1 V on 1 kohm into 1 uF (tau 1 ms) from rest; the max step `dt` */
const rc = dt => ({ bsc: 1, name: 'rc', sim: { start: 'rest', dt }, parts: [P('V1', 'vdc', [[0, 0], [0, 4]], { v: 1 }), P('R1', 'res', [[0, 0], [4, 0]], { r: 1000 }), P('C1', 'cap', [[4, 0], [4, 4]], { c: 1e-6 }), P('G1', 'gnd', [[0, 4]])], wires: [[0, 4, 4, 4]], labels: [{ name: 'OUT', at: [4, 0] }], probes: [] });
/** LC: 1 mH and 1 uF, the capacitor starting at 1 V (w0 = 31.6 krad/s, period 198.7 us); the max step `dt` */
const lc = dt => ({ bsc: 1, name: 'lc', sim: { dt }, parts: [P('L1', 'ind', [[0, 0], [0, 4]], { l: 1e-3 }), P('C1', 'cap', [[4, 0], [4, 4]], { c: 1e-6, ic: 1 }), P('G1', 'gnd', [[0, 4]])], wires: [[0, 0, 4, 0], [0, 4, 4, 4]], labels: [{ name: 'OUT', at: [4, 0] }], probes: [] });

/** Every accepted step of the JS engine to `stop`: [t, V(OUT)][] */
function jsRun(doc, stop) {
  const e = new JsEngine();
  const d = e.load(structuredClone(doc));
  assert.deepEqual(d.filter(x => x.severity === 'error'), []);
  e.setDt(doc.sim.dt);
  const key = doc.labels[0].at.join(',');
  const v = () => { const f = e.frame(); return f.nodeV[f.netOfPoint.get(key)]; };
  const out = [[0, v()]];
  e.onStep = () => out.push([e.frame().t, v()]);
  while (e.frame().t < stop) { const r = e.advance(doc.sim.dt, 60000); assert.ok(!r.halted, JSON.stringify(r.diags)); }
  return { out, e };
}
/** Every accepted step of the WASM engine to `stop` (its sampler at every step): [t, V(OUT)][] */
function wasmRun(doc, stop) {
  const e = new wasm.Engine(JSON.stringify(doc));
  e.setDt(doc.sim.dt);
  const k = e.netNames().indexOf('OUT');
  e.setSampler(Int32Array.from([k]), new Uint32Array(0), 1e-300);
  const f0 = e.frame(), out = [[f0.t, f0.nodeV[k]]];
  let rej = 0;
  while (out[out.length - 1][0] < stop) {
    const r = e.advance(doc.sim.dt, 1e9); rej += r.rejected;
    const n = e.sampledLen(), b = new Float64Array(n); e.takeSamples(b);
    for (let j = 0; j < n; j += 2) out.push([b[j], b[j + 1]]);
  }
  e.free();
  return { out, rej };
}
const errOf = (tr, exact) => tr.reduce((m, [t, v]) => Math.max(m, Math.abs(v - exact(t))), 0);

test('RC step: the truncation check holds the error to its tolerance at any max step (closed form 1 - exp(-t / tau))', () => {
  const exact = t => 1 - Math.exp(-t / 1e-3);
  for (const dt of [1e-3, 1e-2]) {
    const { out } = jsRun(rc(dt), 5e-3);
    const err = errOf(out, exact);
    // the first step is a hundredth of the max step (start_tran), then the steps at most double
    assert.ok(Math.abs(out[1][0] - dt / 100) < 1e-15, `first step ${out[1][0]}`);
    for (let k = 2; k < out.length; k++) assert.ok(out[k][0] - out[k - 1][0] <= 2 * (out[k - 1][0] - out[k - 2][0]) * (1 + 1e-9) + 1e-15, `step ${k} grew more than 2x`);
    // reltol 1e-3 x trtol 7 of the charge: 1.2 % of the 1 V step, as in the WASM engine (next tests); the old engine at a
    // fixed max step of 10 tau was 63 % off at its first point
    assert.ok(err < 0.015, `max step ${dt}: error ${err}`);
  }
});

test('LC ring: the trapezoidal rule at the steps of the estimate keeps the amplitude and lags by its own phase error (closed form cos(w0 t))', () => {
  const w0 = 1 / Math.sqrt(1e-3 * 1e-6), T = 2 * Math.PI / w0;
  const { out, e } = jsRun(lc(1e-4), 10 * T);
  // the trapezoidal rule conserves the tank's energy: the peak of the last period within 1 % of 1 V
  const pk = Math.max(...out.filter(([t]) => t > 9 * T && t <= 10 * T).map(x => x[1]));
  assert.ok(Math.abs(pk - 1) < 0.01, `peak ${pk}`);
  // its rotation per step h is 2 atan(w0 h / 2) instead of w0 h: the phase the steps taken give, against the rising zero
  // crossings of the run (the first two steps are backward Euler, whose rotation atan(w0 h) is used for them)
  let ph = 0;
  const zc = [], want = [];
  for (let k = 1; k < out.length; k++) {
    const h = out[k][0] - out[k - 1][0], d = k <= 2 ? Math.atan(w0 * h) : 2 * Math.atan(w0 * h / 2), p0 = ph;
    ph += d;
    // the closed form of the discrete rotation: v = cos(ph); rising through 0 where ph = 3 pi / 2 + 2 pi n
    const n0 = Math.ceil((p0 - 1.5 * Math.PI) / (2 * Math.PI)), target = 1.5 * Math.PI + 2 * Math.PI * n0;
    if (target > p0 && target <= ph) want.push(out[k - 1][0] + h * (target - p0) / d);
    if (out[k - 1][1] < 0 && out[k][1] >= 0) { const [ta, va] = out[k - 1], [tb, vb] = out[k]; zc.push(ta + (tb - ta) * (-va) / (vb - va)); }
  }
  assert.ok(zc.length >= 9 && zc.length === want.length, `${zc.length} crossings, ${want.length} predicted`);
  // within 2 % of a period of the discrete closed form (the linear interpolation between steps of 1 / 8 period)
  for (let k = 0; k < zc.length; k++) assert.ok(Math.abs(zc[k] - want[k]) < 0.02 * T, `crossing ${k}: ${zc[k]} vs ${want[k]}`);
  // a max step of half a period is far beyond what the estimate allows: the steps are its own (8 a period), with rejections
  assert.ok(out.length > 70 && e.rejected > 0, `${out.length} steps, ${e.rejected} rejected`);
});

test('RC and LC: the JS steps are the WASM engine\'s (engine.rs lte_step) and so is the error', { skip: noWasm }, () => {
  for (const [doc, stop, exact] of [[rc(1e-3), 5e-3, t => 1 - Math.exp(-t / 1e-3)], [lc(1e-4), 2e-3, t => Math.cos(t / Math.sqrt(1e-9))]]) {
    const j = jsRun(doc, stop).out, w = wasmRun(doc, stop).out;
    const n = Math.min(j.length, w.length);
    assert.ok(n > 10 && Math.abs(j.length - w.length) <= 3, `${doc.name}: ${j.length} JS steps, ${w.length} WASM`);
    for (let k = 0; k < n; k++) {
      if (w[k][0] > stop) break;
      assert.ok(Math.abs(j[k][0] - w[k][0]) <= 1e-12 * Math.max(1e-6, w[k][0]), `${doc.name} step ${k}: t ${j[k][0]} vs ${w[k][0]}`);
      assert.ok(Math.abs(j[k][1] - w[k][1]) <= 1e-9, `${doc.name} step ${k}: v ${j[k][1]} vs ${w[k][1]}`);
    }
    const ej = errOf(j.filter(x => x[0] <= stop), exact), ew = errOf(w.filter(x => x[0] <= stop), exact);
    assert.ok(Math.abs(ej / ew - 1) < 0.01, `${doc.name}: error JS ${ej}, WASM ${ew}`);
  }
});

test('ringing guard: a zig-zag of the trapezoidal rule opens a Gear-2 window (W_TRAP_GEAR) as engine.rs watch_ringing does', () => {
  // the CMOS Schmitt trigger example rings at its output under the trapezoidal rule after each edge
  const doc = JSON.parse(fs.readFileSync(path.join(here, '..', '..', 'examples', 'logic-families', 'cmos-schmitt-trigger-6t.bsc'), 'utf8'));
  const e = new JsEngine();
  e.load(structuredClone(doc));
  e.setDt(doc.sim?.dt ?? 5e-6);
  const notes = [];
  while (e.frame().t < 2e-2) { const r = e.advance(1e-4, 60000); notes.push(...r.diags.filter(d => d.code === 'W_TRAP_GEAR')); assert.ok(!r.halted); }
  assert.equal(notes.length, 1, 'the note comes once');
  assert.match(notes[0].message, /switched to Gear for 4 steps/);
  if (wasm) {
    const w = new wasm.Engine(JSON.stringify(doc));
    w.setDt(doc.sim?.dt ?? 5e-6);
    const wn = [];
    while (w.frame().t < 2e-2) { const r = w.advance(1e-4, 1e9); wn.push(...(r.diags ?? []).filter(d => d.code === 'W_TRAP_GEAR')); }
    w.free();
    assert.equal(wn.length, 1);
    assert.equal(wn[0].message.slice(0, 45), notes[0].message.slice(0, 45), `WASM: ${wn[0].message.slice(0, 80)}`);
  }
});

test('transmission line (tline.rs, ideal): a 5 ns line into an open end doubles the step after one delay (Branin)', () => {
  // 1 V step behind 50 ohm into a 50 ohm line, open at B: A sees 0.5 V until the reflection is back at 2 td, B 1 V from td
  const doc = { bsc: 1, name: 'tl', sim: { dt: 1e-10 }, parts: [
    P('V1', 'vpulse', [[0, 0], [0, 4]], { v1: 0, v2: 1, delay: 1e-9, rise: 1e-11, fall: 1e-11, width: 1, period: 2 }),
    P('R1', 'res', [[0, 0], [4, 0]], { r: 50 }),
    P('T1', 'tline', [[4, 0], [4, 4], [8, 0], [8, 4]], { z0: 50, td: 5e-9, len: 1 }, { variant: 'ideal' }),
    P('R2', 'res', [[8, 0], [8, 4]], { r: 1e9 }),
    P('G1', 'gnd', [[0, 4]]), P('G2', 'gnd', [[4, 4]]), P('G3', 'gnd', [[8, 4]])], wires: [], labels: [{ name: 'A', at: [4, 0] }, { name: 'B', at: [8, 0] }], probes: [] };
  const e = new JsEngine();
  const d = e.load(structuredClone(doc));
  assert.deepEqual(d.filter(x => x.code === 'E_MODEL' || x.severity === 'error'), []);
  e.setDt(1e-10);
  const v = n => { const f = e.frame(); return f.nodeV[f.netOfPoint.get(doc.labels.find(l => l.name === n).at.join(','))]; };
  const at = t => { while (e.frame().t < t) e.advance(Math.max(1e-10, t - e.frame().t), 60000); return [v('A'), v('B')]; };
  const [a1, b1] = at(4e-9), [a2, b2] = at(8e-9), [a3, b3] = at(14e-9);
  assert.ok(Math.abs(a1 - 0.5) < 1e-3 && Math.abs(b1) < 1e-3, `3 ns after the edge: A ${a1}, B ${b1}`);
  assert.ok(Math.abs(a2 - 0.5) < 1e-3 && Math.abs(b2 - 1) < 1e-3, `7 ns: A ${a2}, B ${b2}`);
  assert.ok(Math.abs(a3 - 1) < 1e-3 && Math.abs(b3 - 1) < 1e-3, `13 ns: A ${a3}, B ${b3}`);
});

test('ldo (power.rs Ldo): an LM317 (adj3) holds V(OUT) - V(ADJ) at vref, and the 79xx (neg3) holds -5 V', () => {
  // adj3: OUT - ADJ = 1.25 V; 240 ohm OUT -> ADJ, 720 ohm ADJ -> 0: V(OUT) = 1.25 (1 + 720 / 240) + iadj 720 = 5.036 V
  const doc = { bsc: 1, name: 'ldo', sim: { dt: 1e-5 }, parts: [
    P('V1', 'vdc', [[0, 0], [0, 4]], { v: 12 }),
    P('U1', 'ldo', [[8, 4], [12, 0], [4, 0]], { vdo: 2, ilim: 1.5 }, { variant: 'adj3' }),
    P('R1', 'res', [[12, 0], [8, 4]], { r: 240 }), P('R2', 'res', [[8, 4], [8, 8]], { r: 720 }), P('RL', 'res', [[12, 0], [12, 8]], { r: 100 }),
    P('G1', 'gnd', [[0, 4]]), P('G2', 'gnd', [[8, 8]]), P('G3', 'gnd', [[12, 8]])], wires: [[0, 0, 4, 0]], labels: [{ name: 'OUT', at: [12, 0] }, { name: 'ADJ', at: [8, 4] }], probes: [] };
  const e = new JsEngine();
  assert.deepEqual(e.load(structuredClone(doc)).filter(x => x.code === 'E_MODEL' || x.severity === 'error'), []);
  e.advance(1e-3, 60000);
  const f = e.frame(), v = n => f.nodeV[f.netOfPoint.get(doc.labels.find(l => l.name === n).at.join(','))];
  const vref = v('OUT') - v('ADJ');
  // the error amplifier's gain is 1 / rout (0.02 ohm): the load current 50 mA moves the output by 1 mV
  assert.ok(Math.abs(vref - 1.25) < 2e-3, `V(OUT) - V(ADJ) ${vref}`);
  assert.ok(Math.abs(v('OUT') - (1.25 * 4 + 50e-6 * 720)) < 1e-2, `V(OUT) ${v('OUT')}`);
});

test('dc motor (motors.rs DcMotor): stall current V / R at start, then the speed rises to the no-load speed with tau_mech', () => {
  // 3 V rated, 9000 rpm no load, 0.25 A stall (R = 12 ohm), 50 mA no load, tau 30 ms, driven at 3 V from rest
  const doc = { bsc: 1, name: 'm', sim: { start: 'rest', dt: 5e-5 }, parts: [P('V1', 'vdc', [[0, 0], [0, 4]], { v: 3 }), P('M1', 'dcmotor', [[4, 0], [4, 4]], { v_rated: 3, rpm_noload: 9000, i_stall: 0.25, tau_mech: 0.03 }), P('G1', 'gnd', [[0, 4]])], wires: [[0, 0, 4, 0], [0, 4, 4, 4]], labels: [{ name: 'A', at: [4, 0] }], probes: [] };
  const e = new JsEngine();
  assert.deepEqual(e.load(structuredClone(doc)).filter(x => x.code === 'E_MODEL' || x.severity === 'error'), []);
  e.setDt(5e-5);
  e.advance(5e-4, 60000);
  // L / R = 83 us: the current is at the stall value 0.25 A less the back-EMF of the first 0.5 ms
  const i0 = e.frame().pinI[1][0];
  assert.ok(i0 > 0.24 && i0 < 0.25, `current at 0.5 ms ${i0}`);
  e.advance(0.3 - e.frame().t, 60000);
  // ten time constants on: the no-load point (50 mA, 9000 rpm)
  const f = e.frame(), i1 = f.pinI[1][0], rpm = f.extra.M1.rpm;
  assert.ok(Math.abs(i1 - 0.05) < 1e-3, `no-load current ${i1}`);
  assert.ok(Math.abs(rpm - 9000) < 20, `no-load speed ${rpm}`);
});

test('solar cell (sensors.rs Solar): open-circuit voltage and short-circuit current of the single-diode model (closed form)', () => {
  // isc 0.1 A, voc 0.6 V, n 1.3, rs 0.1, rsh 1 k at 1000 W/m2: i0 = isc / (exp(voc / (n Vt)) - 1)
  const VT = 1.38064852e-23 / 1.6021766208e-19 * 300.15, nvt = 1.3 * VT, i0 = 0.1 / (Math.exp(0.6 / nvt) - 1);
  const cell = rl => ({ bsc: 1, name: 'pv', sim: { dt: 1e-5 }, parts: [P('SC', 'solar', [[0, 0], [0, 4]], { isc: 0.1, voc: 0.6, cells: 1, g: 1000 }), P('RL', 'res', [[0, 0], [4, 0]], { r: rl }), P('G1', 'gnd', [[0, 4]])], wires: [[4, 0, 4, 4], [0, 4, 4, 4]], labels: [{ name: 'V', at: [0, 0] }], probes: [] });
  const run = rl => { const e = new JsEngine(); assert.deepEqual(e.load(structuredClone(cell(rl))).filter(x => x.code === 'E_MODEL' || x.severity === 'error'), []); e.advance(1e-4, 60000); const f = e.frame(); return f.nodeV[f.netOfPoint.get('0,0')]; };
  // open circuit: iph = i0 (exp(v / nvt) - 1) + v / rsh (+ the 2 pS of the junction), by bisection
  let lo = 0, hi = 1;
  for (let k = 0; k < 100; k++) { const v = 0.5 * (lo + hi), f = 0.1 - i0 * (Math.exp(v / nvt) - 1) - v / 1e3 - 2e-12 * v - v / 1e9; if (f > 0) lo = v; else hi = v; }
  const voc = run(1e9);
  assert.ok(Math.abs(voc - lo) < 1e-6, `open circuit ${voc} vs ${lo}`);
  // 1 mohm load: the current is the photocurrent less the shunt's share of rs i (the diode is off at 0.1 mV)
  const v = run(1e-3), isc = v / 1e-3, want = 0.1 * 1e3 / (1e3 + 0.1 + 1e-3);
  assert.ok(Math.abs(isc - want) < 1e-5, `short circuit ${isc} vs ${want}`);
});
