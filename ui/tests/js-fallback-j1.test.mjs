// The part types J1 ported to the JS fallback engine (beta J1): vco, pid, amux, relay, the logic chips, pwmctl and the
// MOSFET levels 2 and 3 and VDMOS, each from its Rust device code (crates/bs-engine). Each type gets a small circuit run
// in both engines (the WASM engine where its package is there: BSPICE_LIVE_PKG, else ui/src/engine/wasm/pkg; skipped
// without one), compared at every WASM step, and a closed form where the part has one.
// Run: node --test ui/tests/js-fallback-j1.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false, watch: null }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
const noWasm = wasm ? false : 'no WASM package (BSPICE_LIVE_PKG or ui/src/engine/wasm/pkg)';

const P = (id, type, pins, p = {}, extra = {}) => ({ id, type, pins, p, ...extra });
const doc = (name, dt, parts, wires, labels, sim = {}) => ({ bsc: 1, name, sim: { dt, ...sim }, parts, wires, labels: labels.map(([n, at]) => ({ name: n, at })), probes: [] });

/** Every accepted step of the JS engine to `stop`: [t, V(label)...] */
function jsRun(d, stop, names) {
  const e = new JsEngine();
  const diags = e.load(structuredClone(d));
  assert.deepEqual(diags.filter(x => x.severity === 'error' || x.code === 'E_MODEL' || x.code === 'W_OP'), [], 'JS load');
  e.setDt(d.sim.dt);
  const keys = names.map(n => d.labels.find(l => l.name === n).at.join(','));
  const row = () => { const f = e.frame(); return [f.t, ...keys.map(k => f.nodeV[f.netOfPoint.get(k)])]; };
  const out = [row()];
  e.onStep = () => out.push(row());
  while (out[out.length - 1][0] < stop) { const r = e.advance(d.sim.dt * 50, 60000); assert.ok(!r.halted, JSON.stringify(r.diags)); }
  return out;
}
/** Every accepted step of the WASM engine to `stop`, the same rows */
function wasmRun(d, stop, names) {
  const e = new wasm.Engine(JSON.stringify(d));
  e.setDt(d.sim.dt);
  const nn = e.netNames(), ix = names.map(n => nn.indexOf(n));
  assert.ok(ix.every(k => k >= 0), `nets ${names} in ${nn}`);
  e.setSampler(Int32Array.from(ix), new Uint32Array(0), 1e-300);
  const f0 = e.frame(), out = [[f0.t, ...ix.map(k => f0.nodeV[k])]], w = ix.length + 1;
  while (out[out.length - 1][0] < stop) {
    e.advance(d.sim.dt * 50, 1e9);
    const n = e.sampledLen(), b = new Float64Array(n); e.takeSamples(b);
    for (let j = 0; j < n; j += w) out.push(Array.from(b.subarray(j, j + w)));
  }
  e.free();
  return out;
}
/** column k of run r at time t (linear between steps) */
function at(r, t, k = 1) {
  let lo = 0, hi = r.length - 1;
  if (t <= r[0][0]) return r[0][k];
  if (t >= r[hi][0]) return r[hi][k];
  while (hi - lo > 1) { const m = (lo + hi) >> 1; if (r[m][0] <= t) lo = m; else hi = m; }
  const a = r[lo], b = r[hi];
  return b[0] === a[0] ? b[k] : a[k] + (b[k] - a[k]) * (t - a[0]) / (b[0] - a[0]);
}
/** the largest |JS - WASM| of column k at the WASM step times up to `stop` */
function worstAt(j, w, k, stop) {
  let worst = 0, when = 0;
  for (const r of w) if (r[0] <= Math.min(stop, j[j.length - 1][0])) { const d = Math.abs(at(j, r[0], k) - r[k]); if (d > worst) { worst = d; when = r[0]; } }
  return [worst, when];
}
/** the times column k crosses lvl upwards (linear between steps) */
const rising = (r, lvl, k = 1) => { const o = []; for (let i = 1; i < r.length; i++) { const a = r[i - 1][k] - lvl, b = r[i][k] - lvl; if (a < 0 && b >= 0) o.push(r[i - 1][0] + (r[i][0] - r[i - 1][0]) * a / (a - b)); } return o; };

test('vco: a 2 V control gives f0 + kvco 2 V = 2 kHz at duty 0.5, its edges where the WASM engine puts them', { skip: noWasm }, () => {
  const d = doc('vco', 1e-6, [
    P('V1', 'vdc', [[0, 0], [0, 4]], { v: 2 }), P('U1', 'vco', [[0, 0], [8, 0], [4, 4]], { f0: 1000, kvco: 500 }),
    P('R1', 'res', [[8, 0], [8, 4]], { r: 10000 }), P('G1', 'gnd', [[0, 4]]),
  ], [[0, 4, 4, 4], [4, 4, 8, 4]], [['CTRL', [0, 0]], ['OUT', [8, 0]]]);
  const stop = 5e-3, j = jsRun(d, stop, ['OUT']), w = wasmRun(d, stop, ['OUT']);
  const ej = rising(j, 2.5), ew = rising(w, 2.5);
  assert.equal(ej.length, ew.length, `${ej.length} JS edges, ${ew.length} WASM`);
  assert.ok(ew.length >= 9, `${ew.length} edges`);
  for (let k = 0; k < ew.length; k++) assert.ok(Math.abs(ej[k] - ew[k]) < 1e-12, `edge ${k}: JS ${ej[k]} WASM ${ew[k]}`);
  // closed form: the period 1 / (1000 + 500 x 2) = 500 us between rising edges (the 10 ns edge's mid point)
  for (let k = 1; k < ej.length; k++) assert.ok(Math.abs(ej[k] - ej[k - 1] - 5e-4) < 2e-9, `period ${ej[k] - ej[k - 1]}`);
  // the output level vhi into 10 kohm behind rout 50 ohm
  const [dv] = worstAt(j, w, 1, stop);
  assert.ok(dv < 1e-9, `V(OUT) ${dv} V apart`);
  assert.ok(Math.abs(at(j, 1e-4) - 5 * 1e4 / (1e4 + 50)) < 1e-9, `high level ${at(j, 1e-4)}`);
});

test('pid: e = 1 V, kp 1, ki 100, fs 10 kHz: u = 1 + 0.01 k at the k-th sample (the DC point is kp e with the integrator held, 0.9.0), as the WASM engine', { skip: noWasm }, () => {
  const d = doc('pid', 1e-5, [
    P('VIN', 'vdc', [[0, 0], [0, 8]], { v: 1 }), P('VSP', 'vdc', [[4, 0], [4, 8]], { v: 2 }),
    P('U1', 'pid', [[0, 0], [4, 0], [12, 0], [8, 8]], { kp: 1, ki: 100, fs: 1e4 }), P('G1', 'gnd', [[0, 8]]),
  ], [[0, 8, 4, 8], [4, 8, 8, 8]], [['OUT', [12, 0]]]);
  const stop = 5e-2, j = jsRun(d, stop, ['OUT']), w = wasmRun(d, stop, ['OUT']);
  const [dv, when] = worstAt(j, w, 1, stop);
  assert.ok(dv < 1e-9, `V(OUT) ${dv} V apart at ${when}`);
  // just before each sample k / fs the output holds the value of sample k - 1 (the edge of tr = 1 ns has long ended)
  for (const k of [1, 2, 10, 100, 250, 399, 450]) {
    const u = Math.min(5, 1 + 0.01 * (k - 1));
    assert.ok(Math.abs(at(j, k / 1e4 - 2e-6) - u) < 1e-9, `sample ${k - 1}: ${at(j, k / 1e4 - 2e-6)} vs ${u}`);
  }
  // the anti-windup holds the output at out_max 5 V
  assert.ok(Math.abs(at(j, 4.95e-2) - 5) < 1e-12);
});

test('amux spst: the switch closes t_bbm after its control rises over tsw, then ron 100 ohm at mid supply divides 2.5 V into 900 ohm (2.25 V), as the WASM engine', { skip: noWasm }, () => {
  const d = doc('amux', 1e-8, [
    P('VDD', 'vdc', [[0, 0], [0, 8]], { v: 5 }), P('VS', 'vdc', [[4, 0], [4, 8]], { v: 2.5 }),
    P('VC', 'vpulse', [[8, 0], [8, 8]], { v1: 0, v2: 5, delay: 1e-6, rise: 1e-8, fall: 1e-8, width: 2e-6, period: 4e-6 }),
    P('U1', 'amux', [[12, 0], [4, 0], [8, 0], [0, 0], [16, 8]], {}, { variant: 'spst' }),
    P('RL', 'res', [[12, 0], [12, 8]], { r: 900 }), P('G1', 'gnd', [[0, 8]]),
  ], [[0, 8, 4, 8], [4, 8, 8, 8], [8, 8, 12, 8], [12, 8, 16, 8]], [['NO', [12, 0]], ['IN', [8, 0]]]);
  const stop = 6e-6, j = jsRun(d, stop, ['NO']), w = wasmRun(d, stop, ['NO']);
  const [dv, when] = worstAt(j, w, 1, stop);
  assert.ok(dv < 1e-6, `V(NO) ${dv} V apart at ${when}`);
  // closed: 2.5 900 / (900 + 100); open: the 1 GOhm roff
  assert.ok(Math.abs(at(j, 2.5e-6) - 2.25) < 1e-6, `closed ${at(j, 2.5e-6)}`);
  assert.ok(Math.abs(at(j, 0.9e-6)) < 1e-5, `open ${at(j, 0.9e-6)}`);
  // the make: still open at the control's mid point + t_bbm, closed by + tsw
  assert.ok(at(j, 1.005e-6 + 1e-8) < 0.01 && at(j, 1.005e-6 + 1e-8 + 1.2e-7) > 2.2, `${at(j, 1.015e-6)} ${at(j, 1.135e-6)}`);
});

test('relay spst_no: a rated 5 V coil step closes NO t_op = 5 ms later (the L/R rise to ipick, then the armature travel, F11), as the WASM engine', { skip: noWasm }, () => {
  const d = doc('relay', 2e-5, [
    P('VC', 'vpulse', [[0, 0], [0, 8]], { v1: 0, v2: 5, delay: 1e-3, rise: 1e-6, fall: 1e-6, width: 1, period: 2 }),
    P('K1', 'relay', [[0, 0], [4, 8], [8, 0], [12, 0]], {}, { variant: 'spst_no' }),
    P('VS', 'vdc', [[8, 0], [8, 8]], { v: 12 }), P('RL', 'res', [[12, 0], [12, 8]], { r: 100 }), P('G1', 'gnd', [[0, 8]]),
  ], [[0, 8, 4, 8], [4, 8, 8, 8], [8, 8, 12, 8]], [['NO', [12, 0]], ['COIL', [0, 0]]]);
  const stop = 9e-3, j = jsRun(d, stop, ['NO']), w = wasmRun(d, stop, ['NO']);
  const cj = rising(j, 6), cw = rising(w, 6);
  assert.equal(cj.length, 1); assert.equal(cw.length, 1);
  assert.ok(Math.abs(cj[0] - cw[0]) < 1e-9, `make JS ${cj[0]} WASM ${cw[0]}`);
  // the drive's mid point 1.0005 ms + t_op 5 ms, the contact's 1 us edge half way
  assert.ok(Math.abs(cj[0] - (1.0005e-3 + 5e-3 + 0.5e-6)) < 2e-6, `make at ${cj[0]}`);
  const [dv, when] = worstAt(j, w, 1, stop);
  assert.ok(dv < 1e-6, `V(NO) ${dv} V apart at ${when}`);
  // closed: 12 V across ron 50 mOhm and 100 ohm
  assert.ok(Math.abs(at(j, 8e-3) - 12 * 100 / 100.05) < 1e-6, `${at(j, 8e-3)}`);
});

/** a part whose pins sit on a row of points, each joined to the net named in `nets` by a label ('' leaves it open) */
function rowPart(id, type, x0, y, nets, p = {}, extra = {}) {
  const pins = nets.map((_, k) => [x0 + 2 * k, y]);
  return { part: P(id, type, pins, p, extra), labels: nets.flatMap((n, k) => (n ? [[n, pins[k]]] : [])) };
}
/** a two-pin part from net a to net b, at its own two points */
function two(id, type, y, a, b, p = {}, extra = {}) {
  const pins = [[100, y], [100, y + 4]];
  return { part: P(id, type, pins, p, extra), labels: [[a, pins[0]], [b, pins[1]]].filter(l => l[0] !== '0') };
}
/** a circuit of rowPart / two pieces; net '0' is ground (a gnd part on each of its points) */
function netDoc(name, dt, pieces, gndPts = []) {
  const parts = pieces.map(x => x.part), labels = pieces.flatMap(x => x.labels);
  pieces.forEach(x => { if (x.part.pins.length === 2 && !x.labels.some(l => l[1] === x.part.pins[1])) parts.push(P(`G${parts.length}`, 'gnd', [x.part.pins[1]])); });
  gndPts.forEach((pt, k) => parts.push(P(`GX${k}`, 'gnd', [pt])));
  return doc(name, dt, parts, [], labels);
}

test('logic 74HC123: a rising B fires a pulse of the 20 ohm discharge to 0.5 % Vcc and the RC charge to 0.362 Vcc, as the WASM engine', { skip: noWasm }, () => {
  const u = rowPart('U1', 'logic', 0, 0, ['', 'TRIG', 'VCC', 'NQ', '', '', '', '', '', '', '', '', 'Q', 'CX', 'RX', 'VCC'], {}, { variant: '123' });
  // 1nA, 2nA, 2B, 2nCLR and GND on ground
  const gp = [0, 7, 8, 9, 10].map(k => u.part.pins[k]);
  const d = netDoc('mono', 2e-7, [u, two('VDD', 'vdc', 10, 'VCC', '0', { v: 5 }), two('VT', 'vpulse', 20, 'TRIG', '0', { v1: 0, v2: 5, delay: 1e-4, rise: 1e-8, fall: 1e-8, width: 5e-5, period: 2e-3 }),
    two('R1', 'res', 30, 'RX', 'VCC', { r: 1e4 }), two('C1', 'cap', 40, 'CX', 'RX', { c: 1e-7 }), two('RQ', 'res', 50, 'Q', '0', { r: 1e5 })], gp);
  const stop = 1.2e-3, j = jsRun(d, stop, ['Q']), w = wasmRun(d, stop, ['Q']);
  const fall = r => { const o = []; for (let i = 1; i < r.length; i++) if (r[i - 1][1] >= 2.5 && r[i][1] < 2.5) o.push(r[i - 1][0] + (r[i][0] - r[i - 1][0]) * (r[i - 1][1] - 2.5) / (r[i - 1][1] - r[i][1])); return o; };
  const uj = rising(j, 2.5), uw = rising(w, 2.5), fj = fall(j), fw = fall(w);
  assert.equal(uj.length, 1); assert.equal(fj.length, 1); assert.equal(uw.length, 1); assert.equal(fw.length, 1);
  assert.ok(Math.abs(uj[0] - uw[0]) < 1e-9 && Math.abs(fj[0] - fw[0]) < 1e-9, `JS ${uj[0]} ${fj[0]} WASM ${uw[0]} ${fw[0]}`);
  // the 20 ohm switch discharges C from Vcc to 0.5 % Vcc, then R charges it from there to 0.362 Vcc
  const width = fj[0] - uj[0], rc = 1e4 * 1e-7, closed = 20 * 1e-7 * Math.log(1 / 0.005) + rc * Math.log((1 - 0.005) / (1 - 0.362));
  // the closed form within 1 % (R's current during the discharge, the 9 ns delays and the input loading are left out)
  assert.ok(Math.abs(width - closed) < 0.01 * closed, `width ${width} vs ${closed}`);
});

test('logic CD4017 at 10 V: each clock edge moves the one high output on, CO high for counts 0 to 4, the CD4000 delay scaled with the supply (100 ns x 5 / 10 V), as the WASM engine', { skip: noWasm }, () => {
  // Q5, Q1, Q0, Q2, Q6, Q7, Q3, VSS, Q8, Q4, Q9, CO, CLK_INH, CLK, RST, VDD
  const u = rowPart('U1', 'logic', 0, 0, ['', 'Q1', 'Q0', '', '', '', 'Q3', '', '', '', '', 'CO', '', 'CLK', '', 'VDD'], {}, { variant: '4017' });
  const gp = [7, 12, 14].map(k => u.part.pins[k]);
  const d = netDoc('cd4017', 1e-7, [u, two('VDD', 'vdc', 10, 'VDD', '0', { v: 10 }), two('VK', 'vpulse', 20, 'CLK', '0', { v1: 0, v2: 10, delay: 1e-5, rise: 1e-8, fall: 1e-8, width: 5e-6, period: 1e-5 }),
    two('R1', 'res', 30, 'Q1', '0', { r: 1e5 }), two('R3', 'res', 40, 'Q3', '0', { r: 1e5 }), two('RC', 'res', 50, 'CO', '0', { r: 1e5 }), two('R0', 'res', 60, 'Q0', '0', { r: 1e5 })], gp);
  const names = ['Q0', 'Q1', 'Q3', 'CO', 'CLK'], stop = 8e-5, j = jsRun(d, stop, names), w = wasmRun(d, stop, names);
  for (let k = 1; k <= 4; k++) { const [dv, when] = worstAt(j, w, k, stop); assert.ok(dv < 1e-6, `${names[k - 1]} ${dv} V apart at ${when}`); }
  // count 0 at the start, 1 after the first rising clock edge (10 us), 3 after the third
  assert.ok(at(j, 9e-6, 1) > 9.9 && at(j, 9e-6, 2) < 0.1, 'count 0');
  assert.ok(at(j, 1.4e-5, 2) > 9.9 && at(j, 1.4e-5, 1) < 0.1, 'count 1');
  assert.ok(at(j, 3.4e-5, 3) > 9.9, 'count 3');
  // CO: high for 0..4, low from the fifth edge (50 us) to the tenth
  assert.ok(at(j, 4.9e-5, 4) > 9.9 && at(j, 5.4e-5, 4) < 0.1, 'carry');
  // Q1 crosses 5 V tpd (50 ns) + half its 25 ns edge after the clock's own 5 V crossing at 10.005 us
  const q1 = rising(j, 5, 2)[0];
  assert.ok(Math.abs(q1 - (1.0005e-5 + 5e-8 + 1.25e-8)) < 2e-9, `Q1 at ${q1}`);
});

test('pwmctl vmode: COMP held at 1.5 V gives duty (1.5 - 0.5) / vramp 2 = 0.5 at fsw 100 kHz, GATE at VIN behind 10 ohm, its edges where the WASM engine puts them', { skip: noWasm }, () => {
  // VIN, GND, FB, COMP, CS, GATE, SS, EN, RT
  const u = rowPart('U1', 'pwmctl', 0, 0, ['VIN', '', 'FB', 'COMP', 'CS', 'GATE', 'SS', 'VIN', 'RT'], { fsw: 1e5 }, { variant: 'vmode' });
  const d = netDoc('pwm', 1e-7, [u, two('VIN', 'vdc', 10, 'VIN', '0', { v: 12 }), two('VC', 'vdc', 20, 'COMP', '0', { v: 1.5 }), two('RG', 'res', 30, 'GATE', '0', { r: 1000 }),
    two('RF', 'res', 40, 'FB', '0', { r: 1e4 }), two('RC', 'res', 50, 'CS', '0', { r: 1e4 }), two('RS', 'res', 60, 'SS', '0', { r: 1e4 }), two('RT', 'res', 70, 'RT', '0', { r: 1e4 })], [u.part.pins[1]]);
  const stop = 6e-5, j = jsRun(d, stop, ['GATE']), w = wasmRun(d, stop, ['GATE']);
  const hi = 12 * 1000 / 1010, fall = r => { const o = []; for (let i = 1; i < r.length; i++) if (r[i - 1][1] >= hi / 2 && r[i][1] < hi / 2) o.push(r[i - 1][0] + (r[i][0] - r[i - 1][0]) * (r[i - 1][1] - hi / 2) / (r[i - 1][1] - r[i][1])); return o; };
  const uj = rising(j, hi / 2), uw = rising(w, hi / 2), fj = fall(j), fw = fall(w);
  assert.equal(uj.length, uw.length); assert.equal(fj.length, fw.length);
  assert.ok(uj.length >= 6 && fj.length >= 5, `${uj.length} rising, ${fj.length} falling edges`);
  for (let k = 0; k < uw.length; k++) assert.ok(Math.abs(uj[k] - uw[k]) < 1e-12, `rise ${k}: JS ${uj[k]} WASM ${uw[k]}`);
  for (let k = 0; k < fw.length; k++) assert.ok(Math.abs(fj[k] - fw[k]) < 1e-12, `fall ${k}: JS ${fj[k]} WASM ${fw[k]}`);
  // the clock ticks at k / fsw, the ramp ends the pulse at 0.5 / fsw (located to 1 ns); the output crosses half its high
  // level where the edge's weight w (smoothstep over 10 ns) gives g w 12 V / (g + 1 mS) = hi / 2, g = w / 10 + (1 - w) / 7
  const vAt = x => { const g = x / 10 + (1 - x) / 7; return g * x * 12 / (g + 1e-3); };
  let lo = 0, up = 1; for (let k = 0; k < 60; k++) { const m = (lo + up) / 2; if (vAt(m) < hi / 2) lo = m; else up = m; }
  let a = 0, b = 1; for (let k = 0; k < 60; k++) { const m = (a + b) / 2; if (m * m * (3 - 2 * m) < lo) a = m; else b = m; }
  const tr = a * 1e-8, tf = (1 - a) * 1e-8;
  // (to 0.1 ns: the crossing is read off the steps linearly)
  for (let k = 1; k < uj.length; k++) assert.ok(Math.abs(uj[k] - (k * 1e-5 + tr)) < 1e-10, `tick ${k} at ${uj[k]}, closed form ${k * 1e-5 + tr}`);
  for (let k = 0; k < fj.length; k++) assert.ok(Math.abs(fj[k] - (k * 1e-5 + 5e-6 + tf)) < 2e-9, `end ${k} at ${fj[k]}`);
  assert.ok(Math.abs(at(j, 2.25e-5) - hi) < 1e-6, `high level ${at(j, 2.25e-5)}`);
});

/** a MOSFET with its drain on RD to VDD and its gate (and bulk) on sources, labels D, G */
function mosBench({ type = 'nmos', mp, vdd = 5, vg = 3, rd = 1000, vb = null }) {
  const parts = [
    P('VDD', 'vdc', [[0, 0], [0, 8]], { v: vdd }), P('RD', 'res', [[0, 0], [8, 0]], { r: rd }),
    P('M1', type, vb === null ? [[8, 0], [4, 4], [8, 8]] : [[8, 0], [4, 4], [8, 8], [12, 4]], mp, vb === null ? {} : { variant: '4pin' }),
    P('VG', 'vdc', [[4, 4], [4, 12]], { v: vg }), P('G1', 'gnd', [[0, 12]]),
  ];
  if (vb !== null) parts.push(P('VB', 'vdc', [[12, 4], [12, 12]], { v: vb }));
  return doc('mos', 1e-7, parts, [[0, 8, 0, 12], [0, 12, 4, 12], [4, 12, 8, 12], [8, 8, 8, 12], [8, 12, 12, 12]], [['D', [8, 0]], ['G', [4, 4]]]);
}
const L2 = { level: 2, vto: 0.7, nsub: 1e16, uo: 600, ucrit: 1e4, uexp: 0.1, vmax: 5e4, xj: 5e-7, neff: 1, nfs: 1e11, delta: 0.5, l: 2e-6, w: 2e-5, cj: 2e-4, cjsw: 5e-10, ad: 4e-11, as: 4e-11, pd: 2.4e-5, ps: 2.4e-5, cgso: 3e-10, cgdo: 3e-10 };
const L2b = { level: 2, vto: 0.8, kp: 4e-5, gamma: 0.5, phi: 0.65, lambda: 0.02, l: 3e-6, w: 3e-5, tox: 4e-8 };
const L3 = { level: 3, vto: 0.7, tox: 2e-8, nsub: 1e17, uo: 500, theta: 0.1, eta: 0.05, kappa: 0.5, vmax: 1.5e5, xj: 2e-7, nfs: 1e11, delta: 0.5, l: 1e-6, w: 1e-5, ld: 5e-8, cgso: 2e-10, cgdo: 2e-10 };
const L3b = { level: 3, vto: 0.9, kp: 6e-5, gamma: 0.4, phi: 0.7, theta: 0.05, kappa: 0.2, l: 2e-6, w: 2e-5, xl: 1e-7, wd: 1e-7, delvto: 0.05 };

/** the drain current into M1 of a mosBench at its operating point, and V(D) */
function mosOp(eng, d, name = '') {
  if (eng === 'js') { const j = new JsEngine(); const dg = j.load(structuredClone(d)).filter(x => x.severity === 'error' || x.code === 'W_OP' || x.code === 'E_MODEL'); assert.deepEqual(dg, [], name); const f = j.frame(); return [f.nodeV[f.netOfPoint.get('8,0')], f.pinI[2][0]]; }
  const e = new wasm.Engine(JSON.stringify(d)), fw = e.frame(), r = [fw.nodeV[e.netNames().indexOf('D')], fw.pinI[2][0]]; e.free(); return r;
}
const MOS23 = [['L2', L2], ['L2 kp/gamma/lambda', L2b], ['L3', L3], ['L3 kp/xl/wd/delvto', L3b]];

test('MOSFET levels 2 and 3: at forced terminal voltages the JS drain current is the WASM one to 1e-12 (mos.rs ids2 / ids3, both polarities, bulk bias, every region)', { skip: noWasm }, () => {
  let n = 0;
  for (const [nm, mp] of MOS23) for (const [type, s] of [['nmos', 1], ['pmos', -1]]) {
    const m = { ...mp, vto: s * mp.vto };
    for (const vg of [0.3, 0.7, 1, 2, 5]) for (const vd of [0.01, 0.3, 1, 3, 5]) for (const vb of [0, -2]) {
      // the drain held by a source through 1 nOhm, the gate and bulk by sources: the current is the model's at those voltages
      const d = mosBench({ type, mp: m, vdd: s * vd, vg: s * vg, rd: 1e-9, vb: s * vb });
      const [, ij] = mosOp('js', d), [, iw] = mosOp('wasm', d);
      assert.ok(ij === iw || Math.abs(ij - iw) <= 1e-12 * Math.abs(iw), `${nm} ${type} vg ${vg} vd ${vd} vb ${vb}: JS ${ij} WASM ${iw}`);
      n++;
    }
  }
  assert.equal(n, 400);
});

test('MOSFET levels 2 and 3: the JS operating point solves the circuit (KCL against the WASM model at that point) and lies within the Newton tolerance of the WASM point', { skip: noWasm }, () => {
  const cases = [];
  for (const [nm, mp] of MOS23) {
    for (const vg of [0, 0.5, 0.8, 1.2, 2, 3.5, 5]) cases.push([`${nm} vg ${vg}`, { mp, vg, rd: 2000 }]);
    for (const rd of [1e2, 1e4, 1e6]) cases.push([`${nm} rd ${rd}`, { mp, vg: 3, rd }]);
    cases.push([`${nm} bulk -2 V`, { mp, vg: 2.5, rd: 2000, vb: -2 }]);
    for (const vg of [0, -1, -2.5, -5]) cases.push([`${nm} pmos vg ${vg}`, { type: 'pmos', mp: { ...mp, vto: -mp.vto }, vdd: -5, vg, rd: 2000 }]);
  }
  for (const [name, c] of cases) {
    const vdd = c.vdd ?? 5, [vj] = mosOp('js', mosBench(c)), [vw] = mosOp('wasm', mosBench(c));
    // the WASM model's drain current at the JS drain voltage carries the resistor's current: KCL to 1e-9 of it
    const [, iw] = mosOp('wasm', mosBench({ ...c, vdd: vj, rd: 1e-9 })), ir = (vdd - vj) / c.rd;
    assert.ok(Math.abs(iw - ir) <= 1e-9 * Math.abs(ir) + 1e-15, `${name}: KCL ${iw} vs ${ir} A at V(D) ${vj}`);
    // engine.rs newton stops within reltol 1e-3 of the voltage plus vntol 1 uV (L2 at vg 5: WASM 5.9 uV off the exact point)
    assert.ok(Math.abs(vj - vw) <= 1e-3 * Math.abs(vw) + 1e-6, `${name}: V(D) JS ${vj} WASM ${vw}`);
  }
});

test('MOSFET levels 2 and 3 switching: a CMOS inverter of each level driven by a 2 ns edge takes the WASM waveform (Meyer charges, junction caps)', { skip: noWasm }, () => {
  for (const [nm, mp] of [['L2', L2], ['L3', L3]]) {
    const pm = { ...mp, vto: -mp.vto, uo: (mp.uo ?? 600) / 2.5 };
    const d = doc(`inv ${nm}`, 1e-10, [
      P('VDD', 'vdc', [[0, 0], [0, 12]], { v: 5 }), P('VIN', 'vpulse', [[-4, 6], [-4, 12]], { v1: 0, v2: 5, delay: 2e-9, rise: 2e-9, fall: 2e-9, width: 2e-8, period: 4e-8 }),
      P('MP', 'pmos', [[8, 0], [4, 6], [8, 6], [8, 0]], pm, { variant: '4pin' }), P('MN', 'nmos', [[8, 12], [4, 6], [8, 6], [8, 12]], mp, { variant: '4pin' }),
      P('CL', 'cap', [[8, 6], [12, 6]], { c: 5e-14 }), P('G1', 'gnd', [[0, 12]]),
    ], [[0, 0, 8, 0], [-4, 6, 4, 6], [0, 12, 8, 12], [-4, 12, 0, 12], [12, 6, 12, 12], [8, 12, 12, 12]], [['OUT', [8, 6]], ['IN', [4, 6]]]);
    // the nmos drain is OUT, its source and bulk ground; the pmos drain OUT, its source and bulk VDD
    d.parts[2].pins = [[8, 6], [4, 6], [8, 0], [8, 0]]; d.parts[3].pins = [[8, 6], [4, 6], [8, 12], [8, 12]];
    const stop = 8e-8, j = jsRun(d, stop, ['OUT']), w = wasmRun(d, stop, ['OUT']);
    const [dv, when] = worstAt(j, w, 1, stop);
    assert.ok(dv < 1e-3, `${nm}: V(OUT) ${dv} V apart at ${when}`);
    const cj = rising(j, 2.5), cw = rising(w, 2.5);
    assert.equal(cj.length, cw.length, nm);
    for (let k = 0; k < cw.length; k++) assert.ok(Math.abs(cj[k] - cw[k]) < 1e-12, `${nm} edge ${k}: JS ${cj[k]} WASM ${cw[k]}`);
  }
});

const VD1 = { vto: 3.5, kp: 20, lambda: 0.01, theta: 0.05, mtriode: 1.5, rd: 0.02, rs: 0.005, rg: 2, rds: 1e7, rq: 0.1, vq: 50, cgdmax: 2e-9, cgdmin: 1e-10, cgs: 1.5e-9, a: 0.5,
  is: 1e-11, n: 1.3, rb: 0.01, cjo: 1e-9, vj: 0.7, m: 0.4, bv: 100, ibv: 1e-4, nbv: 2, tt: 1e-7, ksubthres: 0.1, subshift: 0.05, tcvth: -0.004, mu: -1.8, temp: 60 };
// the datasheet path: Rds(on) at 10 V sets KP, its temperature curve TRD1 / TRD2, the gate-charge curve CGS, CGDMAX and A
const VD2 = { vto: 2.8, rdson: 0.044, vgs_rds: 10, rds_t: [[-50, 0.6], [25, 1], [100, 1.5], [175, 2.2]], qg: [[0, 0], [8e-9, 4.5], [2.4e-8, 4.6], [6e-8, 10]], qg_vds: 48, qg_id: 17, bv: 60 };

test('VDMOS: at forced terminal voltages the JS drain current is the WASM one (vdmos.rs, quasi-saturation, weak inversion, the body diode and its breakdown, the datasheet fits)', { skip: noWasm }, () => {
  // without RD, RS, RG, RB every junction sits on a forced terminal: the equations alone, to 1e-12; with them the junctions
  // are on internal nodes that Newton solves (reltol 1e-3 of the current): to 1e-4 plus 1 pA
  // (quasi-saturation needs RD: RQ on RD = 0 makes the drain conductance 1 / 0 at vds = 0 in vdmos.rs as in ngspice)
  const VD1f = { ...VD1, rd: 0, rs: 0, rg: 0, rb: 0, rq: undefined, vq: undefined };
  let n = 0;
  for (const [nm, mp, rel, abs] of [['card without resistors', VD1f, 1e-12, 0], ['card', VD1, 1e-4, 1e-12], ['datasheet at 100 C', { ...VD2, temp: 100 }, 1e-4, 1e-12]]) for (const [type, s] of [['nmos', 1], ['pmos', -1]]) {
    const m = { ...mp, vto: s * mp.vto };
    for (const vg of [0, 2, 3.4, 4, 6, 10]) for (const vd of [-0.65, -0.5, 0.05, 1, 5, 30, 101]) {
      const d = mosBench({ type, mp: m, vdd: s * vd, vg: s * vg, rd: 1e-9 });
      d.parts.find(p => p.id === 'M1').variant = 'vdmos';
      const [, ij] = mosOp('js', d, `${nm} ${type} vg ${vg} vd ${vd}`), [, iw] = mosOp('wasm', d);
      assert.ok(ij === iw || Math.abs(ij - iw) <= rel * Math.abs(iw) + abs, `${nm} ${type} vg ${vg} vd ${vd}: JS ${ij} WASM ${iw}`);
      n++;
    }
  }
  assert.equal(n, 252);
});

test('VDMOS switching: a gate pulse through 10 ohm into the VDMOS switching 24 V across 12 ohm takes the WASM drain waveform (DevCapVDMOS gate charges, the Miller plateau, the body diode charge)', { skip: noWasm }, () => {
  for (const [nm, mp] of [['card', VD1], ['datasheet', VD2]]) {
    const d = doc(`vdmos ${nm}`, 2e-8, [
      P('VDD', 'vdc', [[0, 0], [0, 8]], { v: 24 }), P('RD', 'res', [[0, 0], [8, 0]], { r: 12 }),
      P('M1', 'nmos', [[8, 0], [4, 4], [8, 8]], mp, { variant: 'vdmos' }), P('RG', 'res', [[4, 4], [-4, 4]], { r: 10 }),
      P('VP', 'vpulse', [[-4, 4], [-4, 8]], { v1: 0, v2: 10, delay: 1e-6, rise: 2e-8, fall: 2e-8, width: 2e-6, period: 5e-6 }), P('G1', 'gnd', [[8, 8]]),
    ], [[0, 8, 8, 8], [-4, 8, 0, 8]], [['D', [8, 0]], ['G', [4, 4]]]);
    const stop = 1.2e-5, j = jsRun(d, stop, ['D', 'G']), w = wasmRun(d, stop, ['D', 'G']);
    for (const k of [1, 2]) { const [dv, when] = worstAt(j, w, k, stop); assert.ok(dv < 1e-6, `${nm} ${k === 1 ? 'V(D)' : 'V(G)'} ${dv} V apart at ${when}`); }
    const fall = r => { const o = []; for (let i = 1; i < r.length; i++) if (r[i - 1][1] >= 12 && r[i][1] < 12) o.push(r[i - 1][0] + (r[i][0] - r[i - 1][0]) * (r[i - 1][1] - 12) / (r[i - 1][1] - r[i][1])); return o; };
    const cj = fall(j), cw = fall(w);
    assert.equal(cj.length, cw.length); assert.ok(cw.length >= 2, `${nm}: ${cw.length} turn-on edges`);
    for (let k = 0; k < cw.length; k++) assert.ok(Math.abs(cj[k] - cw[k]) < 1e-12, `${nm} turn-on ${k}: JS ${cj[k]} WASM ${cw[k]}`);
  }
});
