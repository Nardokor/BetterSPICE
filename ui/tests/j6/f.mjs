// J6 group F: the node tests of this group's ports (see ../js-fallback-j6.test.mjs): the board parts (board.rs, the cmc
// curve fit of cmc_curve.rs), the sensors (sensors.rs) and the modules and RF parts (modules.rs, models_b.rs).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { JsEngine, wasm, noWasm, P, doc, example, jsRun, wasmRun, at, worstAt, assertClose, rising, falling, since, withSet, VT } from './harness.mjs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from '../vite-server.mjs';

/** A circuit from parts on named nets: every net is one grid point (pins on it join), net '0' carries a ground part, every
 *  other net a label of its name. parts: [id, type, [net per pin], params, extra fields] */
function ckt(name, dt, parts, sim = {}) {
  const pts = new Map(), pt = n => { if (!pts.has(n)) pts.set(n, [4 * pts.size, 0]); return pts.get(n); };
  const out = parts.map(([id, type, nets, p = {}, extra = {}]) => P(id, type, nets.map(pt), p, extra));
  if (pts.has('0')) out.push(P('G0', 'gnd', [pts.get('0')]));
  return doc(name, dt, out, [], [...pts].filter(([n]) => n !== '0').map(([n, q]) => [n, q]), sim);
}
/** both engines to `stop`, every named net and pin current compared at the WASM steps within tol */
function both(d, stop, nets, pins = [], tol = 1e-9, opt = {}) {
  const j = jsRun(d, stop, nets, pins, opt), w = wasmRun(d, stop, nets, pins);
  assertClose(j.rows, w.rows, [...nets, ...pins.map(([id, k]) => `I(${id} pin ${k + 1})`)], tol, stop);
  return { j, w };
}

// ------------------------------------------------------------------ cmc and its curve fit (cmc_curve.rs)
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..', '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false, watch: null }, optimizeDeps: { noDiscovery: true } });
const CMC = await vite.ssrLoadModule('/src/engine/js/j6/cmc.ts');
const { after } = await import('node:test');
after(() => vite.close());
const choke = example('filters/emi-common-mode-choke-curve').parts.find(p => p.type === 'cmc').p;
const LIDC = [[0, 1e-3], [0.5, 9e-4], [1, 6e-4], [2, 2e-4], [3, 1e-4]];

test('cmc curve fit: the cells, leakage and knee law the JS fit gives equal the WASM engine\'s cmcFit (zcm with zdm, zcm only, with lidc)', { skip: noWasm }, () => {
  for (const [what, pp, tol] of [['zcm + zdm', choke, 1e-6], ['zcm only', { dcr: choke.dcr, zcm: choke.zcm }, 1e-5], ['zcm + zdm + lidc', { ...choke, lidc: LIDC }, 1e-6]]) {
    const w = wasm.cmcFit(JSON.stringify(pp)), j = CMC.modelOf({ id: 'L1', type: 'cmc', pins: [], p: pp });
    assert.ok(w.ok && typeof j !== 'string', what);
    for (const k of ['zm', 'zo', 'zd']) {
      assert.equal(j[k].length, (w[k] ?? []).length, `${what}: ${k} has ${w[k]?.length} cells in WASM`);
      w[k].forEach((c, i) => { for (const q of ['r', 'l', 'c']) { const a = c[q], b = j[k][i][q]; assert.ok(Math.abs(a - b) <= tol * Math.max(Math.abs(a), Math.abs(b)), `${what}: ${k}[${i}].${q} ${b} against WASM ${a}`); } });
    }
    assert.ok(Math.abs(j.llk - w.llk) <= 1e-12 * Math.abs(w.llk), `${what}: llk ${j.llk} against ${w.llk}`);
    if (w.li) for (const q of ['l0', 'ls', 'i0', 'n']) assert.equal(j.li[q], w.li[q], `${what}: lidc ${q}`);
    assert.ok(Math.abs(j.cmFit.rmsDb - w.cmFit.rmsDb) < 1e-6, `${what}: rms ${j.cmFit.rmsDb} dB against ${w.cmFit.rmsDb}`);
  }
});

test('cmc with curves: a 5 MHz common-mode drive through the fitted network as the WASM engine, the DC drop dcr x I', { skip: noWasm }, () => {
  for (const pp of [choke, { ...choke, lidc: LIDC }]) {
    // V1 drives both windings through 50 ohm (common mode), each b side 25 ohm to ground; V2 a DC current through winding 1
    const d = ckt('cmcc', 5e-10, [
      ['V1', 'vsin', ['S', '0'], { amp: 1, freq: 5e6 }], ['R1', 'res', ['S', 'A1'], { r: 50 }], ['R2', 'res', ['S', 'A2'], { r: 50 }],
      ['L1', 'cmc', ['A1', 'B1', 'A2', 'B2'], pp], ['R3', 'res', ['B1', '0'], { r: 25 }], ['R4', 'res', ['B2', '0'], { r: 25 }],
    ]);
    both(d, 1e-6, ['A1', 'B1', 'A2', 'B2'], [['L1', 0], ['L1', 2]], 1e-8);
    const dc = ckt('cmcdc', 1e-6, [['V1', 'vdc', ['S', '0'], { v: 1 }], ['R1', 'res', ['S', 'A1'], { r: 10 }], ['L1', 'cmc', ['A1', 'B1', 'A2', 'B2'], pp], ['R3', 'res', ['B1', '0'], { r: 1 }], ['R4', 'res', ['A2', '0'], { r: 1 }], ['R5', 'res', ['B2', '0'], { r: 1 }]]);
    const r = jsRun(dc, 1e-5, ['A1', 'B1']).rows, i = 1 / (10 + choke.dcr + 1 + 1e-6 * 0), v = at(r, 5e-6, 1) - at(r, 5e-6, 2);
    assert.ok(Math.abs(v - choke.dcr * (at(r, 5e-6, 2) / 1)) < 1e-6 && Math.abs(at(r, 5e-6, 2) - i) < 1e-4, `winding drop ${v} V at ${at(r, 5e-6, 2)} A, closed form dcr x I with I = ${i} A`);
  }
});

test('cmc without curves: two coupled windings (l, k, dcr) under a step as the WASM engine, the DC drop dcr x I', { skip: noWasm }, () => {
  const d = ckt('cmc', 1e-6, [
    ['V1', 'vpulse', ['S', '0'], { v1: 0, v2: 1, delay: 1e-6, rise: 1e-7, fall: 1e-7, width: 8e-3, period: 2e-2 }], ['R1', 'res', ['S', 'A1'], { r: 10 }],
    ['L1', 'cmc', ['A1', 'B1', 'A2', 'B2'], { l: 1e-3, k: 0.98, dcr: 0.2 }], ['R2', 'res', ['B1', '0'], { r: 10 }], ['R3', 'res', ['A2', '0'], { r: 5 }], ['R4', 'res', ['B2', '0'], { r: 5 }],
  ]);
  const { j } = both(d, 1e-2, ['A1', 'B1', 'A2', 'B2'], [['L1', 0], ['L1', 2]], 1e-9);
  const i = 1 / 20.2, r = j.rows, v = at(r, 7.9e-3, 1) - at(r, 7.9e-3, 2);
  assert.ok(Math.abs(v - 0.2 * i) < 1e-6, `drop ${v} V, closed form ${0.2 * i} V`);
});

// ------------------------------------------------------------------ the other board parts (board.rs)

test('board parts: rnet, strain, ferrite, cap3 and conn as the WASM engine (each in a circuit of its own), with the resistor closed forms', { skip: noWasm }, () => {
  const src = ['V1', 'vpulse', ['S', '0'], { v1: 0, v2: 5, delay: 1e-7, rise: 1e-8, fall: 1e-8, width: 2e-6, period: 4e-6 }];
  const r = both(ckt('rn', 1e-8, [src,
    ['RN', 'rnet', ['S', 'R1', 'R2', 'R3', 'R4'], { r: 1000 }, { variant: 'bus4' }], ['RA', 'res', ['R1', '0'], { r: 1000 }],
    ['SG', 'strain', ['S', 'SG'], { r0: 350, gf: 2, strain: 1000 }], ['RB', 'res', ['SG', '0'], { r: 350 }],
    ['J1', 'conn', ['S', 'NC1', 'NC2'], {}, { variant: 'barrel' }], ['RE', 'res', ['NC1', '0'], { r: 1e3 }]]), 6e-6, ['R1', 'SG', 'NC1'], [['RN', 0], ['SG', 0]], 1e-12).j.rows;
  assert.ok(Math.abs(at(r, 2e-6, 1) - 2.5) < 1e-9, `rnet bus: ${at(r, 2e-6, 1)} V, closed form 2.5 V`);
  const rs = 350 * (1 + 2 * 1000 * 1e-6);
  assert.ok(Math.abs(at(r, 2e-6, 2) - 5 * 350 / (350 + rs)) < 1e-9, `strain ${at(r, 2e-6, 2)} V, closed form ${5 * 350 / (350 + rs)} V`);
  assert.ok(Math.abs(at(r, 2e-6, 3)) < 1e-9, `conn joins nothing: ${at(r, 2e-6, 3)} V`);
  // the bead's DC level 5 V x 100 / (100 + dcr): the derating moved L at the edge, so its trapezoidal flux history still swings
  // about it by a few uV (as in the WASM engine), the mean of the last 20 steps of the pulse is the DC level
  const f = both(ckt('fb', 1e-8, [src, ['FB', 'ferrite', ['S', 'FB'], { z100: 600, dcr: 0.15, irated: 0.5 }], ['RC', 'res', ['FB', '0'], { r: 100 }]]), 6e-6, ['FB'], [['FB', 0]], 1e-9).j.rows;
  const last = f.filter(x => x[0] > 1.5e-6 && x[0] < 2.1e-6).slice(-20), mean = last.reduce((a, x) => a + x[1], 0) / last.length;
  assert.ok(Math.abs(mean - 5 * 100 / 100.15) < 2e-6, `ferrite ${mean} V, closed form ${5 * 100 / 100.15} V`);
  // the feed-through's 1 nH halves on 1 nF ring at 160 MHz: a 2 ohm source damps them so the step sequence is the circuit's
  both(ckt('c3', 1e-8, [src, ['RS', 'res', ['S', 'S3'], { r: 2 }], ['C3', 'cap3', ['S3', 'C3', '0'], { c: 1e-9 }], ['RD', 'res', ['C3', '0'], { r: 100 }]]), 6e-6, ['S3', 'C3'], [['C3', 0], ['C3', 2]], 1e-9);
});

test('jumper 3way: state 1 set while running moves c from a to b over the contact edge, as the WASM engine', { skip: noWasm }, () => {
  const d = ckt('jp', 1e-7, [['V1', 'vdc', ['C', '0'], { v: 5 }], ['J1', 'jumper', ['A', 'B', 'C'], { state: 0 }, { variant: '3way' }], ['RA', 'res', ['A', '0'], { r: 1000 }], ['RB', 'res', ['B', '0'], { r: 1000 }]]);
  const { j, w, tsJ, tsW } = withSet(d, ['A', 'B'], 1e-4, ['J1', 'state', 1], 3e-4);
  const on = 5 * 1000 / (1000 + 1e-3);
  assert.ok(Math.abs(at(j, 5e-5, 1) - on) < 1e-9 && Math.abs(at(j, 5e-5, 2)) < 1e-8, `before: A ${at(j, 5e-5, 1)} V (closed form ${on}), B ${at(j, 5e-5, 2)} V`);
  const js = since(j, tsJ), ws = since(w, tsW);
  for (const k of [1, 2]) { const [worst, when] = worstAt(js, ws, k, 1.9e-4); assert.ok(worst < 1e-6, `after the set, column ${k} within 1 uV of WASM, worst ${worst} at ${when}`); }
  assert.ok(Math.abs(at(js, 2e-6, 2) - on) < 1e-9 && at(js, 2e-6, 1) < 1e-6, `after the edge: B ${at(js, 2e-6, 2)} V, A ${at(js, 2e-6, 1)} V`);
});

test('net_tie: its pins joined (a micro-ohm link here, one net in the WASM engine), within 1 uV of WASM', { skip: noWasm }, () => {
  const d = ckt('nt', 1e-6, [['V1', 'vdc', ['S', '0'], { v: 5 }], ['R1', 'res', ['S', 'A'], { r: 1000 }], ['NT', 'net_tie', ['A', 'B']], ['R2', 'res', ['B', '0'], { r: 1000 }]]);
  const j = jsRun(d, 1e-5, ['A', 'B']).rows;
  assert.ok(Math.abs(at(j, 5e-6, 1) - 2.5) < 1e-6 && Math.abs(at(j, 5e-6, 2) - 2.5) < 1e-6, `A ${at(j, 5e-6, 1)} V, B ${at(j, 5e-6, 2)} V, closed form 2.5 V`);
});

// ------------------------------------------------------------------ sensors (sensors.rs)

test('hall switch: b set below brp while running releases the open-drain output after its 100 ns edge, as the WASM engine; hall linear VCC / 2 + sens B VCC / 5 V', { skip: noWasm }, () => {
  const d = ckt('hall', 1e-6, [
    ['V1', 'vdc', ['V', '0'], { v: 5 }], ['U1', 'hall', ['V', '0', 'O'], { b: 15, bop: 10, brp: 7 }, { variant: 'switch' }], ['RP', 'res', ['V', 'O'], { r: 10e3 }],
    ['U2', 'hall', ['V', '0', 'L'], { b: 15, sens: 14 }, { variant: 'linear' }],
  ]);
  const { j, w, tsJ, tsW } = withSet(d, ['O', 'L'], 1e-4, ['U1', 'b', 5], 3e-4);
  const low = 5 * (25 / (1 + 25e-9)) / (10e3 + 25 / (1 + 25e-9));
  assert.ok(Math.abs(at(j, 5e-5, 1) - low) < 1e-5, `on: OUT ${at(j, 5e-5, 1)} V, closed form ${low} V (25 ohm against 10 k)`);
  const k = 0.5 + 14e-3 * 15 / 5;
  assert.ok(Math.abs(at(j, 5e-5, 2) - 5 * k) < 1e-9, `linear: ${at(j, 5e-5, 2)} V, closed form ${5 * k} V`);
  const js = since(j, tsJ), ws = since(w, tsW);
  for (const c of [1, 2]) { const [worst, when] = worstAt(js, ws, c, 1.9e-4); assert.ok(worst < 1e-6, `after the set, column ${c} within 1 uV of WASM, worst ${worst} at ${when}`); }
  assert.ok(at(js, 5e-6, 1) > 4.99, `released: OUT ${at(js, 5e-6, 1)} V`);
});

test('ldr: a lux step set while running moves log R with the t_rise lag, R = r10 (lux / 10)^-gamma, as the WASM engine', { skip: noWasm }, () => {
  const d = ckt('ldr', 1e-4, [['V1', 'vdc', ['V', '0'], { v: 5 }], ['L1', 'ldr', ['V', 'A'], { lux: 2 }], ['R1', 'res', ['A', '0'], { r: 10e3 }]]);
  const { j, w, tsJ, tsW } = withSet(d, ['A'], 10e-3, ['L1', 'lux', 100], 0.1);
  const R = l => Math.min(15e3 * Math.pow(l / 10, -0.7), 1e6), v = r => 5 * 10e3 / (10e3 + r);
  assert.ok(Math.abs(at(j, 5e-3) - v(R(2))) < 1e-9, `2 lux: ${at(j, 5e-3)} V, closed form ${v(R(2))} V`);
  const js = since(j, tsJ), ws = since(w, tsW), [worst, when] = worstAt(js, ws, 1, 0.08);
  assert.ok(worst < 1e-6, `after the set within 1 uV of WASM, worst ${worst} at ${when}`);
  const lnR = t => Math.log(R(100)) + (Math.log(R(2)) - Math.log(R(100))) * Math.exp(-t / 20e-3);
  for (const t of [5e-3, 20e-3, 60e-3]) assert.ok(Math.abs(at(js, t) - v(Math.exp(lnR(t)))) < 2e-4, `${t} s after: ${at(js, t)} V, closed form ${v(Math.exp(lnR(t)))} V`);
});

test('photodiode and phototr: the photocurrent s_lux lux into 10 k, a lux step on the phototransistor with its tr lag, as the WASM engine', { skip: noWasm }, () => {
  const d = ckt('pd', 1e-6, [
    ['V1', 'vdc', ['V', '0'], { v: 5 }], ['D1', 'photodiode', ['A', 'V'], { lux: 1000, s_lux: 5e-8 }], ['R1', 'res', ['A', '0'], { r: 10e3 }],
    ['Q1', 'phototr', ['V', 'E'], { lux: 100 }], ['R2', 'res', ['E', '0'], { r: 1e3 }],
    ['Q2', 'phototr', ['V', 'E2', 'B2'], { lux: 50 }, { variant: '3pin' }], ['R3', 'res', ['E2', '0'], { r: 1e3 }], ['R4', 'res', ['B2', '0'], { r: 1e6 }],
  ]);
  const { j, w, tsJ, tsW } = withSet(d, ['A', 'E', 'E2'], 2e-4, ['Q1', 'lux', 300], 4e-4);
  // the photodiode reverse biased: V(A) = 10 k (iph + i_dark (1 - exp(-v / Vt)))
  const ip = 5e-8 * 1000 + 2e-9;
  assert.ok(Math.abs(at(j, 1e-4, 1) - 1e4 * ip) < 1e-6, `photodiode: ${at(j, 1e-4, 1)} V, closed form ${1e4 * ip} V`);
  const js = since(j, tsJ), ws = since(w, tsW);
  for (const c of [1, 2, 3]) { const [worst, when] = worstAt(js, ws, c, 1.9e-4); assert.ok(worst < 1e-6, `after the set, column ${c} within 1 uV of WASM, worst ${worst} at ${when}`); }
  for (const c of [1, 2, 3]) { const [worst, when] = worstAt(j.filter(r => r[0] <= tsJ), w.filter(r => r[0] <= tsW), c, tsJ); assert.ok(worst < 1e-9, `before the set, column ${c} within 1 nV, worst ${worst} at ${when}`); }
  // the 2-pin phototransistor: the base takes the photocurrent ip = (s_lux lux + i_dark) / bf less the 1 nS base leak, ic = bf
  // times that (Ebers-Moll, vce large), the emitter ic + ip into 1 k
  const ie = l => { const ip = (1e-6 * l + 1e-7) / 500; let ic = 500 * ip; for (let k = 0; k < 50; k++) ic = 500 * (ip - 1e-9 * VT * Math.log(ic / 1e-14 + 1)); return ic + ip; };
  assert.ok(Math.abs(at(j, 1e-4, 2) - 1e3 * ie(100)) < 1e-4 * 1e3 * ie(100), `phototr: ${at(j, 1e-4, 2)} V, closed form ${1e3 * ie(100)} V`);
  assert.ok(Math.abs(at(js, 1.5e-4, 2) - 1e3 * ie(300)) < 1e-4 * 1e3 * ie(300), `phototr after the lux step: ${at(js, 1.5e-4, 2)} V, closed form ${1e3 * ie(300)} V`);
});

// ------------------------------------------------------------------ modules and RF parts (modules.rs, models_b.rs)

test('mic: electret into 2.2 k, mems_analog and mems_pdm clocked at 2 MHz, as the WASM engine; the electret DC level i_d tanh(V / 0.3)', { skip: noWasm }, () => {
  const d = ckt('mic', 1e-6, [
    ['V1', 'vdc', ['V', '0'], { v: 3.3 }], ['R1', 'res', ['V', 'M'], { r: 2.2e3 }], ['M1', 'mic', ['M', '0'], { sens: -42, spl: 94, tone_f: 1000 }, { variant: 'electret' }],
    ['M2', 'mic', ['V', '0', 'MA'], { vbias: 0.9 }, { variant: 'mems_analog' }], ['R2', 'res', ['MA', '0'], { r: 10e3 }],
  ]);
  both(d, 3e-3, ['M', 'MA'], [['M1', 0], ['M2', 0]], 1e-9);
  const p = ckt('pdm', 1e-8, [
    ['V1', 'vdc', ['V', '0'], { v: 3.3 }], ['VC', 'vpulse', ['CK', '0'], { v1: 0, v2: 3.3, delay: 0, rise: 1e-8, fall: 1e-8, width: 2.4e-7, period: 5e-7 }],
    ['M3', 'mic', ['V', '0', 'CK', 'DA', '0'], { spl: 100, tone_f: 20e3 }, { variant: 'mems_pdm' }], ['R3', 'res', ['DA', '0'], { r: 100e3 }],
  ]);
  both(p, 2e-5, ['DA'], [], 1e-6);
});

test('gas, peltier and ota as the WASM engine: the gas heater warming the sensing resistance over tau_heat, the peltier DC dT, the OTA current Iabc tanh(vd / 2 Vt)', { skip: noWasm }, () => {
  const d = ckt('mod', 0.05, [
    ['V1', 'vdc', ['H', '0'], { v: 5 }], ['S1', 'gas', ['H', '0', 'H', 'A'], { ppm: 200, tau_heat: 2 }, { variant: 'mq2' }], ['R1', 'res', ['A', '0'], { r: 10e3 }],
    ['I1', 'idc', ['P', '0'], { i: 1 }], ['T1', 'peltier', ['P', '0'], { r: 2, seebeck: 0.05, rth: 1 }],
  ]);
  const { j } = both(d, 10, ['A', 'P'], [['S1', 2]], 1e-6);
  // peltier at DC: dT = rth (S T i - i^2 r / 2) = 14 K, v = r i + S dT = 2.7 V
  assert.ok(Math.abs(at(j.rows, 0, 2) - (2 + 0.05 * 14)) < 1e-6, `peltier ${at(j.rows, 0, 2)} V, closed form 2.7 V`);
  const o = ckt('ota', 1e-6, [
    ['VP', 'vdc', ['VP', '0'], { v: 15 }], ['VN', 'vdc', ['0', 'VN'], { v: 15 }], ['VI', 'vsin', ['IP', '0'], { amp: 0.02, freq: 1e3 }],
    ['RB', 'res', ['VP', 'IB'], { r: 28.7e3 }], ['U1', 'ota', ['IP', '0', 'IB', 'O', 'VP', 'VN'], { rout: 1e7 }], ['RL', 'res', ['O', '0'], { r: 10e3 }],
  ]);
  // IB sits at V(v-) + 1.2 V: the two engines' operating points of it agree within their Newton tolerance (reltol 1e-3 of 13.8 V)
  const r = both(o, 2e-3, ['IP', 'O', 'IB'], [['U1', 2]], [1e-9, 1e-6, 1e-4, 1e-6]).j.rows;
  const t = 2.5e-4, iabc = at(r, t, 4), vd = at(r, t, 1), io = iabc * Math.tanh(vd / (2 * VT));
  assert.ok(Math.abs(at(r, t, 2) - 1e4 * io) < 2e-3 * Math.abs(1e4 * io) + 1e-6, `ota out ${at(r, t, 2)} V, closed form ${1e4 * io} V at Iabc ${iabc} A`);
});

test('RF parts: antenna, attenuator 10 dB in 50 ohm, saw, balun 1:4 and rfamp 15 dB as the WASM engine, with the attenuator and amplifier closed forms', { skip: noWasm }, () => {
  const d = ckt('rf', 2e-11, [
    ['V1', 'vsin', ['S', '0'], { amp: 0.01, freq: 433.92e6 }], ['RS', 'res', ['S', 'IN'], { r: 50 }],
    ['AT', 'attenuator', ['IN', 'AO', '0'], { atten_db: 10, z0: 50 }], ['RL', 'res', ['AO', '0'], { r: 50 }],
    ['RS2', 'res', ['S', 'SI'], { r: 50 }], ['SW', 'saw', ['SI', 'SO', '0'], {}], ['RL2', 'res', ['SO', '0'], { r: 50 }],
    ['RS3', 'res', ['S', 'BU'], { r: 50 }], ['BL', 'balun', ['BU', '0', 'BP', 'BN'], {}, { variant: '1:4' }], ['RL3', 'res', ['BP', 'BN'], { r: 200 }], ['RG', 'res', ['BN', '0'], { r: 1e6 }],
    ['RS4', 'res', ['S', 'AN'], { r: 50 }], ['AN', 'antenna', ['AN', '0'], { r_rad: 50, x: 20 }, { variant: 'chip' }],
    ['VC', 'vdc', ['VC', '0'], { v: 5 }], ['RS5', 'res', ['S', 'RI'], { r: 50 }], ['U1', 'rfamp', ['RI', 'RO', 'VC', '0'], {}], ['RL5', 'res', ['RO', '0'], { r: 50 }],
  ]);
  const { j } = both(d, 3e-8, ['IN', 'AO', 'SO', 'BP', 'AN', 'RO'], [['U1', 2]], 1e-6);
  // matched 10 dB pad: V(AO) / V(IN) = 1 / sqrt(10); the 15 dB amplifier: V(RO) / V(RI) = 10^(15 / 20) in 50 ohm (small signal, f3db 3 GHz)
  const r = j.rows, pk = (k, t0) => Math.max(...r.filter(x => x[0] > t0).map(x => Math.abs(x[k])));
  assert.ok(Math.abs(pk(2, 1e-8) / pk(1, 1e-8) - 1 / Math.sqrt(10)) < 2e-3, `attenuator ratio ${pk(2, 1e-8) / pk(1, 1e-8)}, closed form ${1 / Math.sqrt(10)}`);
});

test('irrx: the live carrier switched on while running pulls OUT low n_min / f0 later and releases it t_gap after it goes off, as the WASM engine', { skip: noWasm }, () => {
  const d = ckt('ir', 1e-6, [['V1', 'vdc', ['V', '0'], { v: 5 }], ['U1', 'irrx', ['O', '0', 'V'], { carrier: 0 }]]);
  const { j, w, tsJ, tsW } = withSet(d, ['O'], 1e-3, ['U1', 'carrier', 1], 2e-3);
  const js = since(j, tsJ), ws = since(w, tsW), [worst, when] = worstAt(js, ws, 1, 0.9e-3);
  assert.ok(worst < 1e-6, `within 1 uV of WASM after the set, worst ${worst} at ${when}`);
  const fall = falling(js, 2.5);
  assert.equal(fall.length, 1);
  assert.ok(fall[0] > 10 / 38e3 && fall[0] < 10 / 38e3 + 1e-6, `OUT falls ${fall[0]} s after the carrier, closed form n_min / f0 = ${10 / 38e3} s (+ half the 1 us edge)`);
  const nec = ckt('nec', 1e-5, [['V1', 'vdc', ['V', '0'], { v: 5 }], ['U1', 'irrx', ['O', '0', 'V'], { code: 0x00ff20df }]]);
  both(nec, 0.07, ['O'], [], 1e-6);
});
