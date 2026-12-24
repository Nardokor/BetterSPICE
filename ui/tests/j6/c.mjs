// J6 group C: the node tests of this group's ports (see ../js-fallback-j6.test.mjs): the blocks.rs blocks (filter, adc, sh,
// deadtime, softstart, uvlo, ocp) and the analog.rs blocks (mult, inamp, audioamp, bridge_sensor, pot_dual, timer556,
// digipot), each against the WASM engine at every WASM step and against its closed form where it has one.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { wasm, noWasm, P, doc, jsRun, wasmRun, at, assertClose, rising, falling } from './harness.mjs';

// Circuits are given by net names: every pin of a net sits on that net's own grid point (connectivity is geometry), the
// net "0" is ground, and every named net has a label, so V(name) is read in both engines.
function circ(name, dt, parts, sim = {}) {
  const pts = new Map(), pt = n => { if (!pts.has(n)) pts.set(n, [4 * pts.size, 0]); return pts.get(n); };
  pt('0');
  const ps = parts.map(([id, type, nets, p = {}, extra = {}]) => P(id, type, nets.map(pt), p, extra));
  ps.push(P('G0', 'gnd', [pt('0')]));
  return doc(name, dt, ps, [], [...pts.entries()].filter(([n]) => n !== '0'), sim);
}
/** both engines to `stop`: JS and WASM rows of the nets and pins */
function both(d, stop, nets, pins = [], allow = []) { return { j: jsRun(d, stop, nets, pins, { allow }), w: wasmRun(d, stop, nets, pins) }; }
const R = (id, a, b, r) => [id, 'res', [a, b], { r }];
const V = (id, a, b, v) => [id, 'vdc', [a, b], { v }];
const PULSE = (id, a, b, p) => [id, 'vpulse', [a, b], p];
const PWL = (id, a, b, points) => [id, 'vpwl', [a, b], { points }];
/** an LvlOut high level vhi into a load r (rout 50 ohm) */
const hiInto = (r, vhi = 5) => vhi * r / (r + 50);

// ------------------------------------------------------------------ blocks.rs: filter, adc, sh, deadtime, softstart, uvlo, ocp

test('filter fir, iir and biquad: the sampled output of every kind as the WASM engine at every step, the fir and iir step responses in closed form', { skip: noWasm }, () => {
  // a 1 V step at 2.5 ms into three filters at fs 1 kHz, each output through rout 1 ohm into 1 MOhm
  const d = circ('filters', 2e-5, [
    PULSE('V1', 'IN', '0', { v1: 0, v2: 1, delay: 2.5e-3, rise: 1e-6, fall: 1e-6, width: 1, period: 2 }),
    ['U1', 'filter', ['IN', 'F', '0'], { kind: 'fir', fs: 1000, coeffs: [0.25, 0.25, 0.25, 0.25] }],
    ['U2', 'filter', ['IN', 'I', '0'], { kind: 'iir', fs: 1000, coeffs: { b: [0.1], a: [1, -0.9] } }],
    ['U3', 'filter', ['IN', 'B', '0'], { kind: 'biquad', fs: 1000, coeffs: [[0.9853815331024971, -1.8743070561880768, 0.9853815331024971, -1.7499439899830826, 0.8464], [0.2, 0.4, 0.2, -0.5, 0.3]] }],
    R('R1', 'F', '0', 1e6), R('R2', 'I', '0', 1e6), R('R3', 'B', '0', 1e6),
  ]);
  const { j, w } = both(d, 12e-3, ['F', 'I', 'B']);
  assertClose(j.rows, w.rows, ['F', 'I', 'B'], 1e-12);
  const k = 1e6 / (1e6 + 1);
  // the step is first seen by the sample at 3 ms: after sample m (3 + m ms) the fir holds 0.25 (m + 1), the iir 1 - 0.9^(m + 1)
  for (let m = 0; m < 6; m++) {
    const t = 3.5e-3 + m * 1e-3;
    assert.ok(Math.abs(at(j.rows, t, 1) - k * Math.min(0.25 * (m + 1), 1)) < 1e-12, `fir at ${t}: ${at(j.rows, t, 1)}`);
    assert.ok(Math.abs(at(j.rows, t, 2) - k * (1 - 0.9 ** (m + 1))) < 1e-12, `iir at ${t}: ${at(j.rows, t, 2)}`);
  }
  // before the step every section settled at the DC point on 0 V
  assert.ok(Math.abs(at(j.rows, 2e-3, 3)) < 1e-15);
});

test('filter at the DC point: an iir and a biquad settle to H(1) x of a 2 V input, an integrator (sum a = 0) runs, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('settle', 1e-5, [
    V('V1', 'IN', '0', 2),
    ['U1', 'filter', ['IN', 'I', '0'], { kind: 'iir', fs: 1000, coeffs: { b: [0.1, 0.05], a: [1, -0.6] } }],
    ['U2', 'filter', ['IN', 'B', '0'], { kind: 'biquad', fs: 1000, coeffs: [0.2, 0.4, 0.2, -0.5, 0.3] }],
    ['U3', 'filter', ['IN', 'S', '0'], { kind: 'iir', fs: 1000, coeffs: { b: [0.001], a: [1, -1] } }],
    R('R1', 'I', '0', 1e6), R('R2', 'B', '0', 1e6), R('R3', 'S', '0', 1e6),
  ]);
  const { j, w } = both(d, 5e-3, ['I', 'B', 'S']);
  assertClose(j.rows, w.rows, ['I', 'B', 'S'], 1e-12);
  const k = 1e6 / (1e6 + 1);
  assert.ok(Math.abs(at(j.rows, 2.5e-3, 1) - k * 2 * 0.15 / 0.4) < 1e-12, `iir H(1) x: ${at(j.rows, 2.5e-3, 1)}`);
  assert.ok(Math.abs(at(j.rows, 2.5e-3, 2) - k * 2) < 1e-12, `biquad H(1) x: ${at(j.rows, 2.5e-3, 2)}`);
});

test('adc: a 4-bit converter clocked by its clk pin codes a ramp as floor(v / LSB + 1/2) after tconv, fs sampling and sigma-delta, as the WASM engine', { skip: noWasm }, () => {
  const bits = ['D0', 'D1', 'D2', 'D3'];
  const d = circ('adc', 1e-6, [
    PWL('V1', 'AIN', '0', [[0, 0.3], [2e-3, 4.9]]),
    PULSE('V2', 'CLK', '0', { v1: 0, v2: 5, delay: 50e-6, rise: 1e-8, fall: 1e-8, width: 50e-6, period: 100e-6 }),
    ['U1', 'adc', ['AIN', 'CLK', ...bits, '0'], { bits: 4, fs: 0, vref: 5, tconv: 2e-6 }],
    ['U2', 'adc', ['AIN', 'CLK', 'E0', 'E1', 'E2', 'E3', '0'], { bits: 4, fs: 20e3, vref: 5 }],
    ['U3', 'adc', ['AIN', 'CLK', 'S0', 'S1', 'S2', 'S3', '0'], { bits: 4, fs: 2e3, osr: 16, arch: 'sigma_delta', vref: 5 }],
    ...bits.map((b, k) => R(`R${k}`, b, '0', 1e5)),
  ]);
  const nets = [...bits, 'E0', 'E3', 'S0', 'S3'];
  // a clocked converter publishes its code at every round of the DC point (blocks.rs Adc::publish at dc). Its input stands still, so
  // the code does too: a settled point, no W_DC_CYCLE in either engine
  const { j, w } = both(d, 2e-3, nets);
  const we = new wasm.Engine(JSON.stringify(d)), wd = we.advance(1e-6, 1e6)?.diags ?? [];
  we.free();
  for (const e of [j.load, w.load, wd]) assert.ok(!e.some(x => x.code === 'W_DC_CYCLE'), JSON.stringify(e));
  // the point itself: floor(0.3 V / (5 V / 16) + 1/2) = floor(1.46) = 1, so D0 is high into 100 kOhm and the others are low
  for (const r of [j.rows, w.rows]) for (let q = 0; q < 4; q++) assert.ok(Math.abs(r[0][q + 1] - (q === 0 ? hiInto(1e5) : 0)) < 1e-6, `D${q} at the operating point ${r[0][q + 1]} V`);
  assertClose(j.rows, w.rows, nets, 1e-9);
  // the code of U1 at the clock edge k (rising at 50 us + k 100 us), on the outputs 2 us + 5 ns later
  for (let k = 2; k < 19; k += 4) {
    const te = 50e-6 + k * 100e-6, v = 0.3 + 4.6 * te / 2e-3, code = Math.min(Math.floor(v / (5 / 16) + 0.5), 15);
    const got = bits.reduce((s, b, q) => s + (at(j.rows, te + 50e-6, q + 1) > 2.5 ? 1 << q : 0), 0);
    assert.equal(got, code, `code after the clock edge at ${te} s (v ${v} V)`);
  }
});

test('sh: tracks while ctrl is high, holds (with droop) while it is low, the hold node a 1 nF state, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('sh', 1e-6, [
    ['V1', 'vsin', ['IN', '0'], { amp: 1, freq: 1000, offset: 1 }],
    PULSE('V2', 'CTRL', '0', { v1: 0, v2: 5, delay: 0, rise: 1e-8, fall: 1e-8, width: 20e-6, period: 100e-6 }),
    ['U1', 'sh', ['IN', 'CTRL', 'OUT', '0'], { tacq: 1e-6, droop: 100 }],
    R('R1', 'OUT', '0', 1e4),
  ]);
  const { j, w } = both(d, 2e-3, ['IN', 'OUT']);
  assertClose(j.rows, w.rows, ['IN', 'OUT'], 1e-6);
  // a hold from 1.12 ms (ctrl falls at k 100 us + 20 us): the output stays at the input then, less the droop (100 V/s) and
  // the buffer's drop into 10 kOhm (rout 1 ohm)
  const t0 = 1.12e-3, v0 = 1 + Math.sin(2 * Math.PI * 1000 * t0), held = at(j.rows, t0 + 70e-6, 2);
  assert.ok(Math.abs(held - (v0 - 100 * 70e-6) * 1e4 / (1e4 + 1)) < 2e-3, `held ${held} V, input at the hold ${v0} V`);
  assert.ok(Math.abs(at(j.rows, t0 + 70e-6, 1) - held) > 0.1, 'the input moved on while the output held');
});

test('deadtime: outB falls at the input crossing, outA rises td later, the edges from the interpolated crossing, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('dt', 1e-8, [
    PULSE('V1', 'IN', '0', { v1: 0, v2: 5, delay: 1e-6, rise: 1e-7, fall: 1e-7, width: 2e-6, period: 5e-6 }),
    ['U1', 'deadtime', ['IN', 'A', 'B', '0'], { td: 2e-7, vhi: 5 }],
    R('R1', 'A', '0', 1e4), R('R2', 'B', '0', 1e4),
  ]);
  const { j, w } = both(d, 12e-6, ['A', 'B']);
  assertClose(j.rows, w.rows, ['A', 'B'], 1e-6);
  // the input crosses vth + hyst / 2 = 2.55 V at 1 us + 0.51 x 100 ns; outB's 10 ns edge from there, outA's td = 200 ns later
  // (the half-level crossing of the 10 ns smoothstep read linearly between the accepted points: within 0.1 ns)
  const lvl = hiInto(1e4) / 2, tc = 1e-6 + 0.51e-7;
  assert.ok(Math.abs(falling(j.rows, lvl, 2)[0] - (tc + 5e-9)) < 1e-10, `outB falls ${falling(j.rows, lvl, 2)[0]}`);
  assert.ok(Math.abs(rising(j.rows, lvl, 1)[0] - (tc + 2e-7 + 5e-9)) < 1e-10, `outA rises ${rising(j.rows, lvl, 1)[0]}`);
  // and back: outA falls at the falling input's crossing of 2.45 V (3.1 us + 0.51 x 100 ns), outB rises td later
  const tf = 3.1e-6 + 0.51e-7;
  assert.ok(Math.abs(falling(j.rows, lvl, 1)[0] - (tf + 5e-9)) < 1e-10, `outA falls ${falling(j.rows, lvl, 1)[0]}`);
  assert.ok(Math.abs(rising(j.rows, lvl, 2)[0] - (tf + 2e-7 + 5e-9)) < 1e-10, `outB rises ${rising(j.rows, lvl, 2)[0]}`);
});

test('uvlo and softstart: the uvlo output tpd after von, the soft start ramping to vset over tss (half way at tss / 2), back over tdis, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('ss', 1e-6, [
    PWL('V1', 'IN', '0', [[0, 0], [1e-3, 6], [4e-3, 6], [5e-3, 0]]),
    ['U1', 'uvlo', ['IN', 'OK', '0'], { von: 4.5, voff: 4, vhi: 5, tpd: 1e-6 }],
    ['U2', 'softstart', ['OK', 'SS', '0'], { vset: 3.3, tss: 1e-3, tdis: 1e-4, vhi: 5 }],
    R('R1', 'OK', '0', 1e5), R('R2', 'SS', '0', 1e5),
  ]);
  const { j, w } = both(d, 6e-3, ['OK', 'SS']);
  assertClose(j.rows, w.rows, ['OK', 'SS'], 1e-6);
  // V(IN) reaches von 4.5 V at 0.75 ms: OK starts tpd = 1 us later (10 ns edge)
  const k = hiInto(1e5) / 5, up = rising(j.rows, 2.5 * k, 1)[0];
  assert.ok(Math.abs(up - (0.75e-3 + 1e-6 + 5e-9)) < 2e-9, `OK rises at ${up}`);
  // the ramp starts when OK crosses the soft start's 2.55 V: half of vset tss / 2 later, vset after tss (rout 50 ohm into 100 k)
  const ts = rising(j.rows, 2.55, 1)[0];
  assert.ok(Math.abs(at(j.rows, ts + 0.5e-3, 2) - 1.65 * k) < 1e-5, `SS half way ${at(j.rows, ts + 0.5e-3, 2)} at ${ts + 0.5e-3}`);
  assert.ok(Math.abs(at(j.rows, 3.5e-3, 2) - 3.3 * k) < 1e-9, `SS at vset ${at(j.rows, 3.5e-3, 2)}`);
  // voff 4 V at 4.333 ms: OK falls, the output discharges over tdis = 100 us
  assert.ok(at(j.rows, 4.6e-3, 2) < 1e-6, `SS discharged ${at(j.rows, 4.6e-3, 2)}`);
});

test('ocp: a fault tdelay after V(cs) reaches vth, released after tretry when not latched, latched (and inverted) otherwise, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('ocp', 1e-6, [
    PWL('V1', 'CS', '0', [[0, 0], [1e-3, 0.2], [2e-3, 0.2], [3e-3, 0]]),
    ['U1', 'ocp', ['CS', 'F1', '0'], { vth: 0.1, tdelay: 20e-6, latch: 0, tretry: 300e-6 }],
    ['U2', 'ocp', ['CS', 'F2', '0'], { vth: 0.15, tdelay: 5e-6, invert: 1 }],
    R('R1', 'F1', '0', 1e5), R('R2', 'F2', '0', 1e5),
  ]);
  const { j, w } = both(d, 3.5e-3, ['F1', 'F2']);
  assertClose(j.rows, w.rows, ['F1', 'F2'], 1e-6);
  const lvl = hiInto(1e5) / 2, up = rising(j.rows, lvl, 1);
  // CS reaches 0.1 V at 0.5 ms: fault at 0.52 ms; retried after 300 us while still over, the delay counted again
  assert.ok(Math.abs(up[0] - (0.52e-3 + 5e-9)) < 2e-9, `first fault ${up[0]}`);
  assert.ok(Math.abs(up[1] - (0.52e-3 + 300e-6 + 20e-6 + 5e-9)) < 2e-9, `second fault ${up[1]}`);
  // U2 latched (inverted: high until the fault at 0.75 ms + 5 us), stays low
  const dn = falling(j.rows, lvl, 2);
  assert.equal(dn.length, 1);
  assert.ok(Math.abs(dn[0] - (0.755e-3 + 5e-9)) < 2e-9, `U2 fault ${dn[0]}`);
});

// ------------------------------------------------------------------ analog.rs: mult, inamp, audioamp, bridge_sensor, pot_dual, timer556, digipot

const SUP = [V('VP', 'VP', '0', 15), V('VN', 'VN', '0', -15)];

test('mult: w = (x1 - x2)(y1 - y2) / scale + z through its 1 MHz pole, the supply current 4 mA tanh(v / 0.3), as the WASM engine', { skip: noWasm }, () => {
  const d = circ('mult', 1e-6, [
    ...SUP, ['VX', 'vsin', ['X', '0'], { amp: 2, freq: 1000 }], V('VY', 'Y', '0', 3), V('VZ', 'Z', '0', 0.5),
    ['U1', 'mult', ['X', '0', 'Y', '0', 'Z', 'W', 'VP', 'VN'], { scale: 10 }], R('RL', 'W', '0', 1e4),
  ]);
  const pins = [['U1', 5], ['U1', 6], ['U1', 7]];
  const { j, w } = both(d, 3e-3, ['W'], pins);
  assertClose(j.rows, w.rows, ['W', 'I(w)', 'I(v+)', 'I(v-)'], [1e-9, 1e-9, 1e-9, 1e-9]);
  // closed form: the target 0.6 sin + 0.5, smoothly clamped 1 V inside the rails (num.rs sclamp, corner 20 mV), one pole
  // tau = 1 / (2 pi 1 MHz) behind, into 10 kOhm through 1 ohm (within 10 uV: the trapezoidal rule on the 0.16 us pole at the
  // 1 us step)
  const tau = 1 / (2 * Math.PI * 1e6), k = 1e4 / (1e4 + 1);
  const smax = (a, b, wd) => 0.5 * (a + b + Math.sqrt((a - b) ** 2 + wd * wd)), smin = (a, b, wd) => 0.5 * (a + b - Math.sqrt((a - b) ** 2 + wd * wd));
  for (const t of [1.1e-3, 1.37e-3, 2.05e-3]) {
    const want = k * smin(smax(0.6 * Math.sin(2 * Math.PI * 1000 * (t - tau)) + 0.5, -14, 0.02), 14, 0.02);
    assert.ok(Math.abs(at(j.rows, t, 1) - want) < 1e-5, `W at ${t}: ${at(j.rows, t, 1)} against ${want}`);
  }
  // the v+ pin: 4 mA tanh(30 V / 0.3) plus the load current sourced from v+
  const t = 1.25e-3, iw = at(j.rows, t, 1) / 1e4;
  assert.ok(Math.abs(at(j.rows, t, 3) - (4e-3 * Math.tanh(30 / 0.3) + iw)) < 1e-6, `I(v+) ${at(j.rows, t, 3)}`);
});

test('inamp rg, fixed and diff: gain 1 + 2 rf / rg (rg 247 ohm: 201) and gain, the input offset and the common-mode error, as the WASM engine', { skip: noWasm }, () => {
  // the rg form's target carries rf / rbuf = 2.47e6 times its buffers' residuals; with +-15 V the forward-difference steps of
  // its row stay inside the rails (see the report: at +-5 V the two engines part by up to 5 mV)
  const d = circ('inamp', 1e-6, [
    V('VP', 'VP', '0', 15), V('VN', 'VN', '0', -15),
    ['VA', 'vsin', ['A', '0'], { amp: 0.004, freq: 1000, offset: 2.505 }], V('VB', 'B', '0', 2.5),
    ['U1', 'inamp', ['A', 'B', 'G1', 'G2', '0', 'O1', 'VP', 'VN'], {}, { variant: 'rg' }], R('RG', 'G1', 'G2', 247),
    ['U2', 'inamp', ['A', 'B', '0', 'O2', 'VP', 'VN'], { gain: 3, rail: 0.05 }, { variant: 'fixed' }],
    ['U3', 'inamp', ['A', 'B', '0', 'O3', 'VP', 'VN'], { gain: 10, vos: 0, cmrr_db: 60 }, { variant: 'diff' }],
    R('R1', 'O1', '0', 1e4), R('R2', 'O2', '0', 1e4), R('R3', 'O3', '0', 1e4),
  ]);
  const { j, w } = both(d, 3e-3, ['O1', 'O2', 'O3', 'G1']);
  assertClose(j.rows, w.rows, ['O1', 'O2', 'O3', 'G1'], [2e-5, 1e-9, 1e-9, 1e-12]);
  // at the sine's crest (no lag through the poles) vd = 9 mV, vcm = 2.5045 V: U1 201 (vd + vos + vcm / CMRR), U2 3 (the
  // same), U3 10 (vd + vcm / 1000)
  const k = 1e4 / (1e4 + 1), t = 2.25e-3;
  // (the rg form's buffers drive rg through rbuf = 10 mOhm each: the gain is (1 + 2 rf / rg) / (1 + 2 rbuf / rg); its pole
  // tau = 10 / (2 pi gbw) puts the crest of the 4 mV sine phi = 2 pi 1 kHz tau = 0.01 late: cos(phi) / sqrt(1 + phi^2) of it;
  // within 30 uV, the trapezoidal rule at the 1 us step)
  const g1 = 201 / (1 + 0.02 / 247), phi = 0.01, ac = Math.cos(phi) / Math.sqrt(1 + phi * phi);
  assert.ok(Math.abs(at(j.rows, t, 1) - k * g1 * (5e-3 + 4e-3 * ac + 50e-6 + 1e-5 * 2.5045)) < 3e-5, `U1 ${at(j.rows, t, 1)}`);
  assert.ok(Math.abs(at(j.rows, t, 2) - k * 3 * (9e-3 + 50e-6 + 1e-5 * 2.5045)) < 1e-5, `U2 ${at(j.rows, t, 2)}`);
  assert.ok(Math.abs(at(j.rows, t, 3) - k * 10 * (9e-3 + 1e-3 * 2.5045)) < 1e-5, `U3 ${at(j.rows, t, 3)}`);
});

test('audioamp lm386, se with its SD pin and btl class D: the outputs and the supply as the WASM engine, SD located as an event', { skip: noWasm }, () => {
  const d = circ('audio', 1e-6, [
    V('VS', 'VS', '0', 9), ['VI', 'vsin', ['IN', '0'], { amp: 0.01, freq: 1000 }],
    ['U1', 'audioamp', ['G1', '0', 'IN', '0', 'O1', 'VS', 'BYP', 'G8'], {}, { variant: 'lm386' }],
    ['C1', 'cap', ['O1', 'SPK'], { c: 220e-6 }], R('RL', 'SPK', '0', 8),
    PULSE('VSD', 'SD', '0', { v1: 5, v2: 0, delay: 1.2e-3, rise: 1e-6, fall: 1e-6, width: 0.6e-3, period: 10 }),
    ['U2', 'audioamp', ['IN', 'O2', 'VS', '0', 'SD'], { gain: 10 }, { variant: 'se' }], R('R2', 'O2', '0', 1e3),
    ['U3', 'audioamp', ['IN', '0', 'P3', 'M3', 'VS', '0', 'SD'], { gain: 20 }, { variant: 'btl' }], R('R3', 'P3', 'M3', 8),
  ]);
  const pins = [['U3', 4], ['U2', 2]];
  const { j, w } = both(d, 3e-3, ['O1', 'SPK', 'O2', 'P3', 'M3'], pins);
  assertClose(j.rows, w.rows, ['O1', 'SPK', 'O2', 'P3', 'M3', 'I(U3 VDD)', 'I(U2 VDD)'], 1e-6);
  // lm386: VS / 2 + 20 vin (gain 20 without the gain capacitor), the 0.5 ohm output into the 8 ohm load
  assert.ok(Math.abs(at(j.rows, 1.0e-3, 1) - 4.5) < 0.05 && Math.abs(at(j.rows, 2.25e-3, 1) - at(j.rows, 2.75e-3, 1) - 2 * 20 * 0.01 * 8 / 8.5) < 0.01, `lm386 ${at(j.rows, 2.25e-3, 1)} ${at(j.rows, 2.75e-3, 1)}`);
  // se: VDD / 2 + gain vin until SD goes low at 1.2 ms (outputs at 1 GOhm), back after 0.6 ms
  assert.ok(Math.abs(at(j.rows, 0.25e-3, 3) - (4.5 + 0.1) * 1e3 / (1e3 + 0.2)) < 5e-3, `se ${at(j.rows, 0.25e-3, 3)}`);
  assert.ok(Math.abs(at(j.rows, 1.5e-3, 3)) < 1e-3, `se in shutdown ${at(j.rows, 1.5e-3, 3)}`);
  // btl: the load sees gain vin across it (each half 0.2 ohm)
  assert.ok(Math.abs(at(j.rows, 0.25e-3, 4) - at(j.rows, 0.25e-3, 5) - 20 * 0.01 * 8 / 8.4) < 5e-3, `btl ${at(j.rows, 0.25e-3, 4) - at(j.rows, 0.25e-3, 5)}`);
});

test('bridge_sensor and pot_dual: the bridge unbalanced by (sens x + zero) mV/V, the ganged pots on their linear and log tapers, in closed form and as the WASM engine', { skip: noWasm }, () => {
  const d = circ('res', 1e-5, [
    V('VE', 'E', '0', 5),
    ['B1', 'bridge_sensor', ['E', '0', 'OP', 'OM'], { r_bridge: 350, sens: 2, x: 0.5, zero: 0.1 }, { variant: 'loadcell' }],
    ['P1', 'pot_dual', ['E', '0', 'W1', 'E', '0', 'W2'], { r: 10e3, pos: 0.3 }],
    ['P2', 'pot_dual', ['E', '0', 'W3', 'E', '0', 'W4'], { r: 10e3, pos: 0.5 }, { variant: 'log' }],
  ]);
  const { j, w } = both(d, 1e-4, ['OP', 'OM', 'W1', 'W3']);
  assertClose(j.rows, w.rows, ['OP', 'OM', 'W1', 'W3'], 1e-12);
  const dl = (2 * 0.5 + 0.1) * 1e-3;
  assert.ok(Math.abs(at(j.rows, 5e-5, 1) - 5 * (1 + dl) / 2) < 1e-12 && Math.abs(at(j.rows, 5e-5, 2) - 5 * (1 - dl) / 2) < 1e-12, `bridge ${at(j.rows, 5e-5, 1)} ${at(j.rows, 5e-5, 2)}`);
  // the wiper from a: rr f + r_end (r_end 0.5 % of r), to b: rr (1 - f) + r_end; log f = (10^(2 pos) - 1) / 99
  const wip = f => 5 * (10e3 * (1 - f) + 50) / (10e3 + 100);
  assert.ok(Math.abs(at(j.rows, 5e-5, 3) - wip(0.3)) < 1e-12, `pot ${at(j.rows, 5e-5, 3)}`);
  assert.ok(Math.abs(at(j.rows, 5e-5, 4) - wip(9 / 99)) < 1e-12, `log pot ${at(j.rows, 5e-5, 4)}`);
});

test('timer556: two 555 astables on one package, each half as the WASM engine, the periods 0.693 (R1 + 2 R2) C', { skip: noWasm }, () => {
  // pins DIS1 THR1 CTRL1 RST1 OUT1 TRIG1 GND TRIG2 OUT2 RST2 CTRL2 THR2 DIS2 VCC
  const d = circ('556', 1e-6, [
    V('VCC', 'VCC', '0', 9),
    ['U1', 'timer556', ['D1', 'T1', 'C1', 'VCC', 'Q1', 'T1', '0', 'T2', 'Q2', 'VCC', 'C2', 'T2', 'D2', 'VCC']],
    R('RA1', 'VCC', 'D1', 1e3), R('RB1', 'D1', 'T1', 4.7e3), ['CT1', 'cap', ['T1', '0'], { c: 100e-9 }],
    R('RA2', 'VCC', 'D2', 2.2e3), R('RB2', 'D2', 'T2', 10e3), ['CT2', 'cap', ['T2', '0'], { c: 47e-9 }],
    ['CC1', 'cap', ['C1', '0'], { c: 10e-9 }], ['CC2', 'cap', ['C2', '0'], { c: 10e-9 }],
    R('RL1', 'Q1', '0', 1e4), R('RL2', 'Q2', '0', 1e4),
  ]);
  // an astable has no DC state: with the capacitors open THR and TRIG follow the discharge pin, so the output that is high turns itself
  // off and back on. The 556 keeps no saved state, so both engines take the DC point's 20 rounds and say so
  const { j, w } = both(d, 8e-3, ['Q1', 'Q2', 'T1', 'T2'], [], ['W_DC_CYCLE']);
  const we = new wasm.Engine(JSON.stringify(d)), wd = we.advance(1e-6, 1e6)?.diags ?? [];
  we.free();
  for (const e of [j.load, [...w.load, ...wd]]) assert.ok(e.some(x => x.code === 'W_DC_CYCLE' && x.parts.includes('U1')), JSON.stringify(e));
  assertClose(j.rows, w.rows, ['Q1', 'Q2', 'T1', 'T2'], [1e-3, 1e-3, 1e-4, 1e-4]);
  for (const [k, ra, rb, c] of [[1, 1e3, 4.7e3, 100e-9], [2, 2.2e3, 10e3, 47e-9]]) {
    const up = rising(j.rows, 4.5, k), per = (up[up.length - 1] - up[1]) / (up.length - 2), want = Math.LN2 * (ra + 2 * rb) * c;
    assert.ok(Math.abs(per / want - 1) < 0.05, `half ${k}: period ${per} s against ${want} s`);
    const uw = rising(w.rows, 4.5, k);
    assert.equal(up.length, uw.length);
    for (let q = 0; q < up.length; q++) assert.ok(Math.abs(up[q] - uw[q]) < 1e-8, `edge ${q} of half ${k}: ${up[q]} against ${uw[q]}`);
  }
});

test('timer556 with its inputs held settles: no warning, the outputs by hand', { skip: noWasm }, () => {
  const d = circ('556 held', 1e-6, [
    V('VCC', 'VCC', '0', 9), V('VL', 'LOW', '0', 1), V('VH', 'HIGH', '0', 8),
    ['U1', 'timer556', ['D1', 'LOW', 'C1', 'VCC', 'Q1', 'LOW', '0', 'HIGH', 'Q2', 'VCC', 'C2', 'HIGH', 'D2', 'VCC']],
    R('RD1', 'VCC', 'D1', 1e4), R('RD2', 'VCC', 'D2', 1e4), R('RL1', 'Q1', '0', 1e6), R('RL2', 'Q2', '0', 1e6),
  ]);
  const { j, w } = both(d, 1e-5, ['Q1', 'Q2']);
  const we = new wasm.Engine(JSON.stringify(d)), wd = we.advance(1e-6, 1e6)?.diags ?? [];
  we.free();
  for (const e of [j.load, [...w.load, ...wd]]) assert.ok(!e.some(x => x.code === 'W_DC_CYCLE'), JSON.stringify(e));
  // TRIG at 1 V is under VCC / 3 = 3 V: the first half is set, high 1.7 V under VCC. THR at 8 V is over 6 V: the second is reset, 0.1 V
  for (const r of [j.rows, w.rows]) assert.ok(Math.abs(r[0][1] - (9 - 1.7)) < 5e-3 && Math.abs(r[0][2] - 0.1) < 5e-3, `outputs ${r[0][1]} and ${r[0][2]} V`);
});

/** a vpwl through levels (each [time, high]) with 50 ns ramps */
function levels(seq, lo, hi) {
  const pts = [[0, seq[0][1] ? hi : lo]];
  for (let k = 1; k < seq.length; k++) { const [t, h] = seq[k], v = h ? hi : lo, last = pts[pts.length - 1][1]; if (v === last) continue; pts.push([t, last], [t + 50e-9, v]); }
  return pts;
}
test('digipot up / down, SPI and I2C: the wiper moved by nINC, by a 16-bit write and by an I2C write to address 47, as the WASM engine', { skip: noWasm }, () => {
  // up / down (X9C): nCS low, U/nD high for 5 nINC falls, then low for 2
  const inc = [[0, 1]], ud = [[0, 1], [5.2e-4, 0]];
  for (let k = 0; k < 7; k++) inc.push([1e-4 + k * 1e-4, 0], [1.5e-4 + k * 1e-4, 1]);
  // SPI (MCP41x1): nCS low from 50 us, 16 SCK rises every 10 us with the word 0000 00 + 77 on SDI, nCS high at 250 us
  const word = 77, sck = [[0, 0]], sdi = [[0, 0]];
  for (let b = 0; b < 16; b++) { const t = 60e-6 + b * 10e-6; sdi.push([t, (word >> (15 - b)) & 1]); sck.push([t + 5e-6, 1], [t + 9e-6, 0]); }
  // I2C (MCP4017): START, 0x5E (address 47, write), ACK, 0x55, ACK, STOP; the bit period 10 us, SDA through 1 kOhm
  const bytes = [0x5e, 0x55], scl = [[0, 1], [10e-6, 0]], sda = [[0, 1], [5e-6, 0]];
  let t = 10e-6;
  for (const by of bytes) {
    for (let b = 0; b < 9; b++) { sda.push([t + 2e-6, b < 8 ? (by >> (7 - b)) & 1 : 1]); scl.push([t + 5e-6, 1], [t + 10e-6, 0]); t += 10e-6; }
  }
  sda.push([t + 2e-6, 0]); scl.push([t + 5e-6, 1]); sda.push([t + 7e-6, 1]);
  const d = circ('digipot', 1e-6, [
    V('V5', 'V5', '0', 5),
    PWL('VI', 'INC', '0', levels(inc, 0, 5)), PWL('VU', 'UD', '0', levels(ud, 0, 5)),
    ['U1', 'digipot', ['INC', 'UD', 'V5', '0', 'W1', '0', '0', 'V5'], {}, { variant: 'updown' }], R('R1', 'W1', '0', 1e6),
    PULSE('VCS', 'CS', '0', { v1: 5, v2: 0, delay: 50e-6, rise: 50e-9, fall: 50e-9, width: 200e-6, period: 1 }),
    PWL('VK', 'SCK', '0', levels(sck, 0, 5)), PWL('VD', 'SDI', '0', levels(sdi, 0, 5)),
    ['U2', 'digipot', ['CS', 'SCK', 'SDI', '0', 'V5', 'W2', '0', 'V5'], {}, { variant: 'spi' }], R('R2', 'W2', '0', 1e6),
    PWL('VC', 'SCL', '0', levels(scl, 0, 5)), PWL('VA', 'SDAM', '0', levels(sda, 0, 5)), R('RS', 'SDAM', 'SDA', 1e3),
    ['U3', 'digipot', ['V5', '0', 'SCL', 'SDA', 'W3', '0'], {}, { variant: 'i2c' }], R('RW', 'V5', 'W3', 1e4),
  ]);
  const { j, w } = both(d, 1e-3, ['W1', 'W2', 'W3', 'SDA']);
  assertClose(j.rows, w.rows, ['W1', 'W2', 'W3', 'SDA'], [1e-9, 1e-9, 1e-9, 1e-6]);
  for (const id of ['U1', 'U2', 'U3']) assert.equal(j.frame.extra[id].code, w.frame.extra[id].code, `${id} code`);
  assert.equal(j.frame.extra.U1.code, 53); assert.equal(j.frame.extra.U2.code, 77); assert.equal(j.frame.extra.U3.code, 0x55);
  // up / down wiper at code 53 of 99 steps, r_w 75 ohm in series, into 1 MOhm
  const f = 53 / 99, rh = 1e4 * (1 - f) + 75, rl = 1e4 * f + 75, rp = rl * 1e6 / (rl + 1e6);
  assert.ok(Math.abs(at(j.rows, 0.9e-3, 1) - 5 * rp / (rp + rh)) < 1e-9, `W1 ${at(j.rows, 0.9e-3, 1)}`);
  // the target's ACK after the address pulls SDA low through 100 ohm against the master's 1 kOhm
  assert.ok(Math.abs(at(j.rows, 10e-6 + 8 * 10e-6 + 7e-6, 4) - 5 * 100 / 1100) < 0.05, `SDA at the address ACK ${at(j.rows, 97e-6, 4)}`);
});
