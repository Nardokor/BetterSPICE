// The part types J4 ported to the JS fallback engine (beta J4), each from its Rust device code (crates/bs-engine/src/devices):
// sw, the LED arrays, pfd, divider, xo, darr, bridge, gatedrv, ultrasonic, pir, touch, hbridge, can, chip, buckic, servo, stepper,
// hbridge2 and stepdrv. Each type gets a small circuit run in both engines (the WASM engine where its package is there:
// BSPICE_LIVE_PKG, else ui/src/engine/wasm/pkg; skipped without one), compared at every WASM step, and a closed form where
// the part has one. The four groups the ports were made in keep their own helpers, each in a block of its own.
// Run: node --test ui/tests/js-fallback-j4.test.mjs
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

// ------------------------------------------------------------------ group A: sw, the LED arrays (seg7, led_rgb), pfd, divider, xo
{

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
const falling = (r, lvl, k = 1) => { const o = []; for (let i = 1; i < r.length; i++) { const a = r[i - 1][k] - lvl, b = r[i][k] - lvl; if (a >= 0 && b < 0) o.push(r[i - 1][0] + (r[i][0] - r[i - 1][0]) * a / (a - b)); } return o; };
const VT = 1.38064852e-23 / 1.6021766208e-19 * 300.15;
/** rows r from the time ts on, with the time counted from ts */
const since = (r, ts) => r.filter(x => x[0] >= ts).map(x => [x[0] - ts, ...x.slice(1)]);

/** Both engines to t1, then `set` (id, key, value) in each, then on to t2: each engine's rows [t, V(label)...] and the time
 *  it took the value at */
function withSet(d, names, t1, set, t2) {
  const e = new JsEngine();
  assert.deepEqual(e.load(structuredClone(d)).filter(x => x.severity === 'error' || x.code === 'E_MODEL'), [], 'JS load');
  e.setDt(d.sim.dt);
  const keys = names.map(n => d.labels.find(l => l.name === n).at.join(','));
  const row = () => { const f = e.frame(); return [f.t, ...keys.map(k => f.nodeV[f.netOfPoint.get(k)])]; };
  const j = [row()];
  e.onStep = () => j.push(row());
  const w = new wasm.Engine(JSON.stringify(d)); w.setDt(d.sim.dt);
  const nn = w.netNames(), ix = names.map(n => nn.indexOf(n));
  w.setSampler(Int32Array.from(ix), new Uint32Array(0), 1e-300);
  const f0 = w.frame(), wr = [[f0.t, ...ix.map(k => f0.nodeV[k])]], wd = ix.length + 1;
  const runW = t => { while (wr[wr.length - 1][0] < t) { w.advance(d.sim.dt * 50, 1e9); const n = w.sampledLen(), b = new Float64Array(n); w.takeSamples(b); for (let q = 0; q < n; q += wd) wr.push(Array.from(b.subarray(q, q + wd))); } };
  const runJ = t => { while (j[j.length - 1][0] < t) { const r = e.advance(d.sim.dt * 50, 60000); assert.ok(!r.halted, JSON.stringify(r.diags)); } };
  runJ(t1); runW(t1);
  const tsJ = j[j.length - 1][0], tsW = wr[wr.length - 1][0];
  assert.equal(e.setParam(...set), null); w.setParam(...set);
  runJ(t2); runW(t2);
  w.free();
  return { j, w: wr, tsJ, tsW };
}

test('sw spdt: state 0 joins com to a through ron, state 1 set while running opens a at once and makes com-b t_break later, as the WASM engine', { skip: noWasm }, () => {
  // V1 5 V on COM, A and B each 1 kOhm to ground
  const d = doc('sw', 1e-6, [
    P('V1', 'vdc', [[0, 0], [0, 10]], { v: 5 }), P('S1', 'sw', [[0, 0], [4, 0], [8, 0]], { state: 0 }, { variant: 'spdt' }),
    P('R1', 'res', [[4, 0], [4, 10]], { r: 1000 }), P('R2', 'res', [[8, 0], [8, 10]], { r: 1000 }), P('G1', 'gnd', [[0, 10]]),
  ], [[0, 10, 4, 10], [4, 10, 8, 10]], [['A', [4, 0]], ['B', [8, 0]]]);
  const { j, w, tsJ, tsW } = withSet(d, ['A', 'B'], 1e-3, ['S1', 'state', 1], 3.5e-3);
  const on = 5 * 1000 / (1000 + 0.02), off = 5 * 1000 / (1000 + 1e9);
  // before the set: the same steps in both engines
  for (const k of [1, 2]) { const [worst, when] = worstAt(j.filter(r => r[0] <= tsJ), w.filter(r => r[0] <= tsW), k, Math.min(tsJ, tsW)); assert.ok(worst < 1e-9, `before the set, column ${k} within 1 nV of WASM, worst ${worst} V at ${when}`); }
  assert.ok(Math.abs(at(j, 0.5e-3, 1) - on) < 1e-9 && Math.abs(at(j, 0.5e-3, 2) - off) < 1e-9, `A ${at(j, 0.5e-3, 1)} V (closed form ${on}), B ${at(j, 0.5e-3, 2)} V (${off})`);
  // after it, each engine from the time it took the value: A opens over T_EDGE = 1 us, B makes t_break = 1 ms later
  const js = since(j, tsJ), ws = since(w, tsW);
  for (const k of [1, 2]) { const [worst, when] = worstAt(js, ws, k, 2.4e-3); assert.ok(worst < 1e-6, `after the set, column ${k} within 1 uV of WASM, worst ${worst} V at ${when} after the set`); }
  assert.ok(at(js, 1.5e-6, 1) < 1e-3, `A open 1.5 us after the set: ${at(js, 1.5e-6, 1)} V`);
  assert.ok(at(js, 1e-3 - 1e-7, 2) < 1e-3, `B still open just before t_break: ${at(js, 1e-3 - 1e-7, 2)} V`);
  assert.ok(Math.abs(at(js, 1e-3 + 1.5e-6, 2) - on) < 1e-9, `B made t_break + T_EDGE after the set: ${at(js, 1e-3 + 1.5e-6, 2)} V, closed form ${on} V`);
  const up = rising(js, on / 2, 2);
  assert.equal(up.length, 1);
  assert.ok(up[0] > 1e-3 && up[0] < 1e-3 + 1e-6, `B crosses half its level ${up[0]} s after the set, inside [t_break, t_break + 1 us]`);
});

test('sw push_no with bounce: a press set while running chatters three times within bounce, then stays closed, as the WASM engine', { skip: noWasm }, () => {
  const d = doc('swb', 1e-6, [
    P('V1', 'vdc', [[0, 0], [0, 10]], { v: 5 }), P('S1', 'sw', [[0, 0], [4, 0]], { bounce: 2e-3 }, { variant: 'push_no' }),
    P('R1', 'res', [[4, 0], [4, 10]], { r: 1000 }), P('G1', 'gnd', [[0, 10]]),
  ], [[0, 10, 4, 10]], [['A', [4, 0]]]);
  const { j, w, tsJ, tsW } = withSet(d, ['A'], 0.5e-3, ['S1', 'pressed', 1], 4e-3);
  const js = since(j, tsJ), ws = since(w, tsW);
  const [worst, when] = worstAt(js, ws, 1, 3.4e-3);
  assert.ok(worst < 1e-6, `A within 1 uV of WASM after the press, worst ${worst} V at ${when}`);
  // common.rs Contact::go: closed at 0, open at 10 %, closed at 25 %, open 45 %, closed 55 %, open 75 %, closed from 80 %
  const ups = rising(js, 2.5), dns = falling(js, 2.5), b = 2e-3;
  assert.equal(ups.length, 4); assert.equal(dns.length, 3);
  [0, 0.25, 0.55, 0.8].forEach((f, k) => assert.ok(ups[k] > f * b && ups[k] < f * b + 1e-6, `make ${k} at ${ups[k]} s, closed form ${f * b} s + under 1 us`));
  [0.1, 0.45, 0.75].forEach((f, k) => assert.ok(dns[k] > f * b && dns[k] < f * b + 1e-6, `break ${k} at ${dns[k]} s, closed form ${f * b} s + under 1 us`));
});

test('seg7 cc and led_rgb ca: each LED of the fitted law i = is (exp(v / 2 Vt) - 1), is = if_test / exp(vf / 2 Vt), through 470 ohm from 5 V, as the WASM engine', { skip: noWasm }, () => {
  // seg7: segments a .. dp each through 470 ohm from 5 V, com to ground; led_rgb ca: com at 5 V, r g b each through 470 ohm to ground
  const parts = [P('V1', 'vdc', [[0, 0], [0, 20]], { v: 5 }), P('G1', 'gnd', [[0, 20]])], labels = [['VP', [0, 0]]];
  const seg = [], rgb = [];
  for (let s = 0; s < 8; s++) { parts.push(P(`R${s}`, 'res', [[0, 0], [10 + 2 * s, 10]], { r: 470 })); seg.push([10 + 2 * s, 10]); labels.push([`S${s}`, [10 + 2 * s, 10]]); }
  parts.push(P('DS', 'seg7', [...seg, [40, 20]], { vf: 2, if_test: 0.01 }), P('G2', 'gnd', [[40, 20]]));
  for (let k = 0; k < 3; k++) { parts.push(P(`RC${k}`, 'res', [[50 + 2 * k, 10], [50 + 2 * k, 20]], { r: 470 }), P(`GC${k}`, 'gnd', [[50 + 2 * k, 20]])); rgb.push([50 + 2 * k, 10]); labels.push([`C${k}`, [50 + 2 * k, 10]]); }
  parts.push(P('D1', 'led_rgb', [...rgb, [0, 0]], { vf_r: 1.9, vf_g: 3, vf_b: 3.1, if_test: 0.02 }, { variant: 'ca' }));
  const d = doc('leds', 1e-6, parts, [], labels);
  const names = labels.map(l => l[0]).slice(1), stop = 2e-5;
  const j = jsRun(d, stop, names), w = wasmRun(d, stop, names);
  names.forEach((n, i) => { const [worst, when] = worstAt(j, w, i + 1, stop); assert.ok(worst < 1e-9, `${n} within 1 nV of WASM, worst ${worst} V at ${when}`); });
  // closed form: the LED voltage v with (vs - v) / 470 = is (exp(v / 2 Vt) - 1) + 1 pS v + gmin 1 pS v, by Newton
  const vled = (vs, vf, ift) => {
    const vte = 2 * VT, is = ift / Math.exp(vf / vte); let v = vf;
    for (let k = 0; k < 60; k++) { const f = (vs - v) / 470 - is * (Math.exp(v / vte) - 1) - 2e-12 * v, df = -1 / 470 - is * Math.exp(v / vte) / vte - 2e-12; v -= f / df; }
    return v;
  };
  const vs = vled(5, 2, 0.01);
  for (let s = 0; s < 8; s++) assert.ok(Math.abs(at(j, stop, s + 1) - vs) < 1e-6, `segment ${s} at ${at(j, stop, s + 1)} V, closed form ${vs} V`);
  [1.9, 3, 3.1].forEach((vf, k) => { const want = 5 - vled(5, vf, 0.02); assert.ok(Math.abs(at(j, stop, 9 + k) - want) < 1e-6, `rgb cathode ${k} at ${at(j, stop, 9 + k)} V, closed form ${want} V`); });
});

test('pfd: ref leading fb by 20 us sets UP for 20 us plus the reset delay, the reset holds DN low; divider n = 3 high 2 of 3 input periods, as the WASM engine', { skip: noWasm }, () => {
  const pulse = delay => ({ v1: 0, v2: 5, delay, rise: 1e-8, fall: 1e-8, width: 5e-5, period: 1e-4 });
  const d = doc('pll', 1e-6, [
    P('VR', 'vpulse', [[0, 0], [0, 10]], pulse(0)), P('VF', 'vpulse', [[4, 0], [4, 10]], pulse(2e-5)),
    P('U1', 'pfd', [[0, 0], [4, 0], [8, 0], [12, 0], [16, 10]]),
    P('RU', 'res', [[8, 0], [8, 10]], { r: 10000 }), P('RD', 'res', [[12, 0], [12, 10]], { r: 10000 }),
    P('U2', 'divider', [[0, 0], [20, 0], [16, 10]], { n: 3 }), P('RV', 'res', [[20, 0], [20, 10]], { r: 10000 }),
    P('G1', 'gnd', [[0, 10]]),
  ], [[0, 10, 4, 10], [4, 10, 8, 10], [8, 10, 12, 10], [12, 10, 16, 10], [16, 10, 20, 10]], [['UP', [8, 0]], ['DN', [12, 0]], ['DIV', [20, 0]]]);
  const names = ['UP', 'DN', 'DIV'], stop = 1e-3;
  const j = jsRun(d, stop, names), w = wasmRun(d, stop, names);
  names.forEach((n, i) => { const [worst, when] = worstAt(j, w, i + 1, stop); assert.ok(worst < 1e-6, `${n} within 1 uV of WASM, worst ${worst} V at ${when}`); });
  const hi = 5 * 10000 / 10050, half = hi / 2;
  // UP: set at ref's crossing of vth 2.5 V (5 ns into its 10 ns rise), reset tr = 10 ns after fb's crossing at 20 us + 5 ns
  const uu = rising(j, half, 1), ud = falling(j, half, 1);
  assert.ok(uu.length >= 9 && ud.length >= 9, `UP pulses ${uu.length}`);
  for (let k = 1; k < 9; k++) {
    const w0 = ud[k] - uu[k];
    assert.ok(Math.abs(w0 - (2e-5 + 1e-8)) < 2e-9, `UP pulse ${k} ${w0} s, closed form 20 us + the 10 ns reset delay`);
    assert.ok(Math.abs(uu[k] - (k * 1e-4 + 5e-9 + 5e-9)) < 2e-9, `UP edge ${k} at ${uu[k]} s, closed form k 100 us + 5 ns + half the 10 ns edge`);
  }
  // DN: fb's rising edge sets it, and the reset (both set) starts tr later from where DN is at that instant (Edge::go_delayed
  // takes the present value, 0): DN stays low, UP alone carries the phase error
  const dmax = Math.max(...j.map(r => Math.abs(r[2])));
  assert.ok(dmax < 1e-6, `DN stays low, peak ${dmax} V`);
  // divider: rising every 3 input periods, high for 2 of them
  const vu = rising(j, half, 3).filter(t => t > 1e-6), vd = falling(j, half, 3);
  assert.ok(vu.length >= 3, `divider edges ${vu}`);
  for (let k = 1; k < vu.length; k++) assert.ok(Math.abs(vu[k] - vu[k - 1] - 3e-4) < 1e-9, `divider period ${vu[k] - vu[k - 1]} s, closed form 300 us`);
  const fall = vd.find(t => t > vu[1]);
  assert.ok(Math.abs(fall - vu[1] - 2e-4) < 1e-9, `divider high for ${fall - vu[1]} s, closed form 200 us (ceil(3 / 2) input periods)`);
});

test('xo: a 1 MHz module enabled at the DC point runs at once with edges every half period, and a vcxo pulled by VC, as the WASM engine', { skip: noWasm }, () => {
  // X1 xo (EN, GND, OUT, VDD) EN tied to VDD, X2 vcxo with VC at 0.75 VDD (pull 100 ppm full scale: f (1 + 50e-6)), each into 10 kOhm
  const d = doc('xo', 1e-8, [
    P('V1', 'vdc', [[0, 0], [0, 10]], { v: 3.3 }), P('G1', 'gnd', [[0, 10]]),
    P('X1', 'xo', [[0, 0], [4, 10], [4, 0], [0, 0]], { freq: 1e6, startup: 1e-5, tr: 2e-9 }), P('R1', 'res', [[4, 0], [4, 10]], { r: 10000 }),
    P('V2', 'vdc', [[10, 0], [10, 10]], { v: 3.3 * 0.75 }),
    P('X2', 'xo', [[10, 0], [14, 10], [14, 0], [0, 0]], { freq: 1e6, tr: 2e-9 }, { variant: 'vcxo' }), P('R2', 'res', [[14, 0], [14, 10]], { r: 10000 }),
  ], [[0, 10, 4, 10], [4, 10, 10, 10], [10, 10, 14, 10]], [['O1', [4, 0]], ['O2', [14, 0]]]);
  const names = ['O1', 'O2'], stop = 2e-5;
  const j = jsRun(d, stop, names), w = wasmRun(d, stop, names);
  names.forEach((n, i) => { const [worst, when] = worstAt(j, w, i + 1, stop); assert.ok(worst < 1e-6, `${n} within 1 uV of WASM, worst ${worst} V at ${when}`); });
  const hi = 3.3 * 10000 / 10030, half = hi / 2;
  // the crossings are interpolated linearly between steps on the 2 ns smoothstep edges: 0.1 ns of slack
  const u1 = rising(j, half, 1), d1 = falling(j, half, 1), u2 = rising(j, half, 2), uw = rising(w, half, 1);
  assert.equal(u1.length, uw.length);
  u1.forEach((t, k) => assert.ok(Math.abs(t - uw[k]) < 1e-12, `X1 edge ${k} at ${t} s, WASM ${uw[k]} s`));
  // enabled at the DC point (no start-up delay there): the first edge starts at the first step
  assert.ok(u1[0] < 5e-9, `X1's first rising edge at ${u1[0]} s`);
  for (let k = 1; k < u1.length; k++) assert.ok(Math.abs(u1[k] - u1[k - 1] - 1e-6) < 1e-10, `X1 period ${u1[k] - u1[k - 1]} s, closed form 1 us`);
  assert.ok(Math.abs(d1[1] - u1[1] - 0.5e-6) < 1e-10, `X1 high for ${d1[1] - u1[1]} s, closed form duty 0.5 of 1 us`);
  const f2 = 1e6 * (1 + 100e-6 * (0.75 * 3.3 - 0.5 * 3.3) / (0.5 * 3.3));
  for (let k = 1; k < u2.length; k++) assert.ok(Math.abs(u2[k] - u2[k - 1] - 1 / f2) < 1e-10, `X2 period ${u2[k] - u2[k - 1]} s, closed form 1 / ${f2} Hz`);
});
}

// ------------------------------------------------------------------ group B: darr, bridge, gatedrv, the sensor modules (ultrasonic, pir, touch), hbridge
{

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

/** U1's 16 pins on a row at x = 100 + 2 k (in1 .. in7, gnd, com, out7 .. out1) */
const row16 = (n, x0 = 100) => Array.from({ length: n }, (_, k) => [x0 + 2 * k, 0]);

test('darr: one ULN2003 channel sinking 200 mA saturates at vce_sat 0.9 V (0.771 V pair + 0.65 ohm), as the WASM engine', { skip: noWasm }, () => {
  // in1 at x 100, gnd at 114, com at 116, out1 at 130; 12 V through 55.5 ohm into out1 is 200 mA at 0.9 V
  const d = doc('darr', 2e-7, [
    P('V1', 'vpulse', [[100, 0], [100, 10]], { v1: 0, v2: 5, delay: 2e-6, rise: 1e-8, fall: 1e-8, width: 20e-6, period: 40e-6 }),
    P('U1', 'darr', row16(16), {}, { variant: 'uln2003' }), P('G1', 'gnd', [[100, 10]]), P('G2', 'gnd', [[114, 0]]),
    P('V2', 'vdc', [[116, 0], [116, 10]], { v: 12 }), P('G3', 'gnd', [[116, 10]]), P('R1', 'res', [[116, 0], [130, 0]], { r: 55.5 }),
  ], [], [['IN', [100, 0]], ['OUT', [130, 0]]]);
  const stop = 40e-6, j = jsRun(d, stop, ['OUT', 'IN']), w = wasmRun(d, stop, ['OUT', 'IN']);
  const [worst, when] = worstAt(j, w, 1, stop);
  assert.ok(worst < 1e-4, `V(OUT) within 0.1 mV of WASM, worst ${worst} V at ${when}`);
  // on: VCE(sat) at about 200 mA (the datasheet's 0.9 V at 200 mA through the fitted collector resistance)
  const von = at(j, 20e-6), ion = (12 - von) / 55.5;
  assert.ok(Math.abs(ion - 0.2) < 0.005, `sink current ${ion} A`);
  assert.ok(Math.abs(von - 0.9) < 0.02, `VCE(sat) ${von} V at ${ion} A`);
  // off: the output pulled to 12 V (leakage only)
  assert.ok(at(j, 38e-6) > 11.9, `off level ${at(j, 38e-6)} V`);
  // turn-on and turn-off edges (the output's 6 V crossing) within 20 ns of WASM's
  const fall = r => { for (let i = 1; i < r.length; i++) if (r[i - 1][1] > 6 && r[i][1] <= 6) return r[i][0]; return NaN; };
  const riseT = r => { for (let i = 1; i < r.length; i++) if (r[i][0] > 22e-6 && r[i - 1][1] < 6 && r[i][1] >= 6) return r[i][0]; return NaN; };
  assert.ok(Math.abs(fall(j) - fall(w)) < 2e-8, `turn-on ${fall(j)} vs ${fall(w)}`);
  assert.ok(Math.abs(riseT(j) - riseT(w)) < 2e-8, `turn-off ${riseT(j)} vs ${riseT(w)}`);
});

test('bridge: a 10 V 50 Hz full-wave rectifier into 1 kOhm peaks at 10 V less two diode drops of the fitted law, as the WASM engine', { skip: noWasm }, () => {
  // B1 pins ac1 (0,0), ac2 (0,8), + (8,0), - (8,8); the - pin is ground, R1 from + to ground
  const d = doc('bridge', 5e-5, [
    P('V1', 'vsin', [[0, 0], [0, 8]], { amp: 10, freq: 50 }), P('B1', 'bridge', [[0, 0], [0, 8], [8, 0], [8, 8]]),
    P('R1', 'res', [[8, 0], [12, 8]], { r: 1000 }), P('G1', 'gnd', [[8, 8]]),
  ], [[12, 8, 8, 8]], [['OUT', [8, 0]], ['AC1', [0, 0]], ['AC2', [0, 8]]]);
  const stop = 40e-3, j = jsRun(d, stop, ['OUT', 'AC1', 'AC2']), w = wasmRun(d, stop, ['OUT', 'AC1', 'AC2']);
  for (const k of [1, 2, 3]) {
    const [worst, when] = worstAt(j, w, k, stop);
    assert.ok(worst < 1e-6, `column ${k} within 1 uV of WASM, worst ${worst} V at ${when}`);
  }
  // closed form at the crest (t = 5 ms): vout = 10 - 2 vd, vd = vf + n Vt ln(i / if_test) with vf 1 V at if_test 1 A, n 1.8
  const VT = 1.38064852e-23 / 1.6021766208e-19 * 300.15;
  let vo = 8;
  for (let k = 0; k < 50; k++) vo = 10 - 2 * (1 + 1.8 * VT * Math.log(vo / 1000));
  const crest = at(j, 5e-3), trough = at(j, 15e-3);
  assert.ok(Math.abs(crest - vo) < 1e-3, `crest ${crest} V, closed form ${vo} V`);
  assert.ok(Math.abs(trough - vo) < 1e-3, `negative half rectified to ${trough} V`);
});

test('gatedrv: half_bridge HO / LO after tpd, LO with the dead time, levels of the Norton drive into 1 kOhm, as the WASM engine', { skip: noWasm }, () => {
  // U1 HIN (0,0) LIN (2,0) VDD (4,0) GND (6,0) HO (8,0) HS (10,0) LO (12,0) VB (14,0); HS on ground, 100 nF VB - HS
  const d = doc('gatedrv', 1e-9, [
    P('VH', 'vpulse', [[0, 0], [0, 10]], { v1: 0, v2: 5, delay: 1e-6, rise: 1e-8, fall: 1e-8, width: 2e-6, period: 6e-6 }),
    P('VL', 'vpulse', [[2, 0], [2, 10]], { v1: 0, v2: 5, delay: 3.5e-6, rise: 1e-8, fall: 1e-8, width: 2e-6, period: 6e-6 }),
    P('VD', 'vdc', [[4, 0], [4, 10]], { v: 12 }),
    P('U1', 'gatedrv', [[0, 0], [2, 0], [4, 0], [6, 0], [8, 0], [10, 0], [12, 0], [14, 0]], { deadtime: 1e-7 }, { variant: 'half_bridge' }),
    P('CB', 'cap', [[14, 0], [14, 10]], { c: 1e-7 }), P('RH', 'res', [[8, 0], [8, 10]], { r: 1000 }), P('RL', 'res', [[12, 0], [12, 10]], { r: 1000 }),
    P('G0', 'gnd', [[0, 10]]), P('G1', 'gnd', [[2, 10]]), P('G2', 'gnd', [[4, 10]]), P('G3', 'gnd', [[6, 0]]), P('G4', 'gnd', [[10, 0]]),
    P('G5', 'gnd', [[8, 10]]), P('G6', 'gnd', [[12, 10]]), P('G7', 'gnd', [[14, 10]]),
  ], [], [['HO', [8, 0]], ['LO', [12, 0]], ['VB', [14, 0]], ['LIN', [2, 0]]]);
  const stop = 6e-6, names = ['HO', 'LO', 'VB', 'LIN'], j = jsRun(d, stop, names), w = wasmRun(d, stop, names);
  for (const k of [1, 2, 3]) { const [worst, when] = worstAt(j, w, k, stop); assert.ok(worst < 1e-6, `${names[k - 1]} within 1 uV of WASM, worst ${worst} V at ${when}`); }
  // LO high: VDD through rs = 10 V / src_a 2 A = 5 ohm into 1 kOhm
  assert.ok(Math.abs(at(j, 5e-6, 2) - 12 * 0.2 / 0.201) < 1e-4, `LO high ${at(j, 5e-6, 2)} V`);
  // LO's edge starts tpd 20 ns + dead time 100 ns after LIN crosses vth + vhys / 2 = 2.05 V (rise 10 ns from 3.5 us), the
  // crossing located within EVENT_TOL 1 ns: at the edge's middle (2.5 ns in) w = 0.5, g = 0.5 / 5 + 0.5 / (10 / 3), V(LO) =
  // g w 12 / (g + 1 mS)
  const t0 = 3.5e-6 + 1e-8 * 2.05 / 5 + 20e-9 + 100e-9, g = 0.5 / 5 + 0.5 / (10 / 3), vmid = g * 0.5 * 12 / (g + 1e-3);
  const tmid = rising(j.filter(r => r[0] > 3.5e-6), vmid, 2)[0];
  assert.ok(tmid >= t0 + 2.5e-9 - 1e-12 && tmid <= t0 + 3.5e-9, `LO's edge middle at ${tmid}, closed form ${t0 + 2.5e-9} + up to 1 ns`);
  const tmidW = rising(w.filter(r => r[0] > 3.5e-6), vmid, 2)[0];
  assert.ok(Math.abs(tmid - tmidW) < 1e-12, `LO's edge middle ${tmid} vs WASM ${tmidW}`);
  // HO before VB charged: the bootstrap diode charges VB to about VDD - 0.6 V, HO high follows VB
  assert.ok(at(j, 2.5e-6, 3) > 10.5 && Math.abs(at(j, 2.5e-6, 1) - at(j, 2.5e-6, 3) * 0.2 / 0.201) < 0.05, `HO ${at(j, 2.5e-6, 1)} V on VB ${at(j, 2.5e-6, 3)} V`);
});

test('ultrasonic: a 20 us TRIG pulse gives ECHO 0.25 ms after its fall for the round trip 2 dist / 343 m/s, as the WASM engine', { skip: noWasm }, () => {
  // S1 VCC (0,0) TRIG (2,0) ECHO (4,0) GND (6,0); 10 kOhm on ECHO
  const d = doc('sonar', 1e-6, [
    P('VS', 'vdc', [[0, 0], [0, 10]], { v: 5 }), P('VT', 'vpulse', [[2, 0], [2, 10]], { v1: 0, v2: 5, delay: 1e-4, rise: 1e-7, fall: 1e-7, width: 2e-5, period: 1 }),
    P('S1', 'ultrasonic', [[0, 0], [2, 0], [4, 0], [6, 0]], { dist: 0.5 }), P('RE', 'res', [[4, 0], [4, 10]], { r: 1e4 }),
    P('G0', 'gnd', [[0, 10]]), P('G1', 'gnd', [[2, 10]]), P('G2', 'gnd', [[4, 10]]), P('G3', 'gnd', [[6, 0]]),
  ], [], [['ECHO', [4, 0]], ['TRIG', [2, 0]]]);
  const stop = 4e-3, j = jsRun(d, stop, ['ECHO', 'TRIG']), w = wasmRun(d, stop, ['ECHO', 'TRIG']);
  const [worst, when] = worstAt(j, w, 1, stop);
  assert.ok(worst < 1e-6, `V(ECHO) within 1 uV of WASM, worst ${worst} V at ${when}`);
  // TRIG falls through 1.5 V at 100 us + 100 ns rise + 20 us + 70 ns (located within EVENT_TOL 1 ns); ECHO's 1 us edge
  // starts 0.25 ms later and ends on a breakpoint (a step lands there), high 2 x 0.5 / 343 s, level 5 V x 10 k / (10 k + 50)
  const tf = 1e-4 + 1e-7 + 2e-5 + 1e-7 * 3.5 / 5, hi = 5 * 1e4 / (1e4 + 50);
  const upEnd = j.find(r => r[1] >= hi - 1e-9)[0], dnEnd = j.find(r => r[0] > upEnd && r[1] <= 1e-9)[0];
  assert.ok(upEnd >= tf + 0.25e-3 + 1e-6 - 1e-12 && upEnd <= tf + 0.25e-3 + 1e-6 + 1e-9, `ECHO's rising edge ends at ${upEnd}, closed form ${tf + 0.25e-3 + 1e-6} (+ EVENT_TOL)`);
  assert.ok(Math.abs(dnEnd - upEnd - 2 * 0.5 / 343) < 1e-12, `ECHO width ${dnEnd - upEnd}, closed form ${2 * 0.5 / 343}`);
  assert.ok(Math.abs(at(j, 2e-3) - hi) < 1e-6, `ECHO high ${at(j, 2e-3)} V`);
});

test('pir: motion set while running drives OUT to 3.3 V behind 100 ohm, held t_hold after it clears (Module::update)', () => {
  // P1 VCC (0,0) OUT (2,0) GND (4,0); 10 kOhm on OUT
  const d = doc('pir', 1e-4, [
    P('VS', 'vdc', [[0, 0], [0, 10]], { v: 5 }), P('P1', 'pir', [[0, 0], [2, 0], [4, 0]], { t_hold: 0.05 }), P('RO', 'res', [[2, 0], [2, 10]], { r: 1e4 }),
    P('G0', 'gnd', [[0, 10]]), P('G1', 'gnd', [[2, 10]]), P('G2', 'gnd', [[4, 0]]),
  ], [], [['OUT', [2, 0]]]);
  const e = new JsEngine();
  assert.deepEqual(e.load(structuredClone(d)).filter(x => x.severity === 'error' || x.code === 'E_MODEL'), []);
  e.setDt(1e-4);
  const key = '2,0', v = () => { const f = e.frame(); return f.nodeV[f.netOfPoint.get(key)]; };
  const run = t => { while (e.frame().t < t - 1e-12) e.advance(1e-3, 60000); };
  run(0.01);
  assert.ok(Math.abs(v()) < 1e-6, `OUT low without motion: ${v()} V`);
  assert.equal(e.setParam('P1', 'motion', 1), null);
  run(0.02);
  assert.ok(Math.abs(v() - 3.3 * 1e4 / (1e4 + 100)) < 1e-6, `OUT high ${v()} V`);
  assert.equal(e.setParam('P1', 'motion', 0), null);
  const tClear = e.frame().t;
  run(tClear + 0.045);
  assert.ok(v() > 3, `held for t_hold: ${v()} V`);
  run(tClear + 0.06);
  assert.ok(Math.abs(v()) < 1e-6, `low after t_hold: ${v()} V`);
});

test('touch: a touch set while running switches Q t_resp later, TOG toggles on each touch, as the WASM engine (Module::update)', { skip: noWasm }, () => {
  // T1 Q (0,0) VSS (2,0) I (4,0) AHLB (6,0) VDD (8,0) TOG (10,0); TOG tied to VDD, AHLB to VSS, 10 kOhm on Q
  const d = doc('touch', 1e-4, [
    P('VS', 'vdc', [[8, 0], [8, 10]], { v: 3.3 }), P('T1', 'touch', [[0, 0], [2, 0], [4, 0], [6, 0], [8, 0], [10, 0]], { t_resp: 0.01 }),
    P('RQ', 'res', [[0, 0], [0, 10]], { r: 1e4 }), P('RT', 'res', [[10, 0], [8, 0]], { r: 1 }),
    P('G0', 'gnd', [[8, 10]]), P('G1', 'gnd', [[0, 10]]), P('G2', 'gnd', [[2, 0]]), P('G3', 'gnd', [[6, 0]]),
  ], [], [['Q', [0, 0]]]);
  const e = new JsEngine();
  assert.deepEqual(e.load(structuredClone(d)).filter(x => x.severity === 'error' || x.code === 'E_MODEL'), []);
  e.setDt(1e-4);
  const ww = new wasm.Engine(JSON.stringify(d)); ww.setDt(1e-4);
  const kq = ww.netNames().indexOf('Q');
  const vj = () => { const f = e.frame(); return f.nodeV[f.netOfPoint.get('0,0')]; }, vw = () => ww.frame().nodeV[kq];
  const run = t => { while (e.frame().t < t - 1e-12) e.advance(1e-3, 60000); while (ww.frame().t < t - 1e-12) ww.advance(1e-3, 1e9); };
  const hi = 3.3 * 1e4 / (1e4 + 50), seen = [];
  const step = (t, touch) => { if (touch !== null) { e.setParam('T1', 'touch', touch); ww.setParam('T1', 'touch', touch); } run(t); seen.push([vj(), vw()]); };
  step(0.005, null); step(0.006, 1); step(0.0155, null); step(0.0175, null); step(0.02, 0); step(0.04, null); step(0.041, 1); step(0.06, null);
  ww.free();
  // each value is set at the end of the previous run: touch at 5 ms (Q at 15 ms), released at 17.5 ms (TOG: Q stays), touched
  // again at 40 ms (Q toggles low at 50 ms)
  const want = [0, 0, hi, hi, hi, hi, hi, 0];
  seen.forEach(([j, w], k) => { assert.ok(Math.abs(j - w) < 1e-6, `point ${k}: JS ${j} V, WASM ${w} V`); assert.ok(Math.abs(j - want[k]) < 1e-3, `point ${k}: Q ${j} V, want ${want[k]}`); });
});

test('hbridge: in1_in2 forward, reverse and brake into R-L, and the ilim chopping, as the WASM engine', { skip: noWasm }, () => {
  // U1 VM (0,0) GND (2,0) IN1 (4,0) IN2 (6,0) OUT1 (8,0) OUT2 (10,0); 10 ohm + 1 mH from OUT1 (via M) to OUT2
  const mk = ilim => doc('hbridge', 2e-7, [
    P('VM', 'vdc', [[0, 0], [0, 10]], { v: 12 }),
    P('V1', 'vpulse', [[4, 0], [4, 10]], { v1: 0, v2: 5, delay: 1e-5, rise: 1e-8, fall: 1e-8, width: 6e-4, period: 2e-3 }),
    P('V2', 'vpulse', [[6, 0], [6, 10]], { v1: 0, v2: 5, delay: 8e-4, rise: 1e-8, fall: 1e-8, width: 6e-4, period: 2e-3 }),
    P('U1', 'hbridge', [[0, 0], [2, 0], [4, 0], [6, 0], [8, 0], [10, 0]], { ilim }, { variant: 'in1_in2' }),
    P('R1', 'res', [[8, 0], [8, 6]], { r: 10 }), P('L1', 'ind', [[8, 6], [10, 0]], { l: 1e-3 }),
    P('G0', 'gnd', [[0, 10]]), P('G1', 'gnd', [[2, 0]]), P('G2', 'gnd', [[4, 10]]), P('G3', 'gnd', [[6, 10]]),
  ], [], [['OUT1', [8, 0]], ['M', [8, 6]], ['OUT2', [10, 0]]]);
  const names = ['OUT1', 'M', 'OUT2'], stop = 1.6e-3;
  const d = mk(3.6), j = jsRun(d, stop, names), w = wasmRun(d, stop, names);
  for (const k of [1, 2, 3]) { const [worst, when] = worstAt(j, w, k, stop); assert.ok(worst < 1e-5, `${names[k - 1]} within 10 uV of WASM, worst ${worst} V at ${when}`); }
  // forward settled (5 tau = 0.45 ms after 10 us): 12 V over 10 ohm + 2 rds_on 0.5 ohm
  const i = (r, t) => (at(r, t, 1) - at(r, t, 2)) / 10;
  assert.ok(Math.abs(i(j, 6e-4) - 12 / 11) < 2e-3, `forward current ${i(j, 6e-4)} A, closed form ${12 / 11} A`);
  assert.ok(Math.abs(i(j, 1.39e-3) + 12 / 11) < 2e-3, `reverse current ${i(j, 1.39e-3)} A`);
  // ilim 0.5 A: the high side opens for 25 us whenever it sources more than ilim, so the current stays at about ilim
  const dc = mk(0.5), jc = jsRun(dc, 7e-4, names), wc = wasmRun(dc, 7e-4, names);
  for (const k of [1, 2, 3]) { const [worst, when] = worstAt(jc, wc, k, 7e-4); assert.ok(worst < 1e-5, `chopping: ${names[k - 1]} within 10 uV of WASM, worst ${worst} V at ${when}`); }
  let pk = 0; for (const r of jc) if (r[0] > 1e-4) pk = Math.max(pk, (r[1] - r[2]) / 10);
  assert.ok(pk > 0.49 && pk < 0.5 * 1.02 + 1e-3, `chopped peak ${pk} A against ilim 0.5 A`);
});
}

// ------------------------------------------------------------------ group C: can, chip (rtc, eeprom, spi_flash, generic), buckic
{

/** A circuit from parts given as [id, type, [net names per pin], params, variant]: every pin at a point of its own with
 *  a label of its net; net '0' is ground. */
function circuit(name, list, sim = {}) {
  const parts = [], labels = [];
  let y = 0;
  for (const [id, type, nets, p = {}, variant] of list) {
    const pins = nets.map((_, k) => [k * 2, y]);
    parts.push({ id, type, pins, p, ...(variant ? { variant } : {}) });
    nets.forEach((n, k) => { if (n) labels.push({ name: n, at: pins[k] }); });
    y += 4;
  }
  parts.push({ id: 'G0', type: 'gnd', pins: [[0, y]] });
  labels.push({ name: '0', at: [0, y] });
  return { bsc: 1, name, sim: { dt: 1e-6, ...sim }, parts, wires: [], labels, probes: [] };
}
const mcu = (id, nets, code) => ['U1', 'mcu', ['VDD', '0', ...nets], { code }];
const supply = ['V1', 'vdc', ['VDD', '0'], { v: 3.3 }];

/** Every accepted step of both engines to `stop`: rows [t, V(name)...], the Console lines and the warnings */
function runs(doc, stop, names) {
  const dt = doc.sim.dt;
  const e = new wasm.Engine(JSON.stringify(doc));
  e.setDt(dt);
  const nn = e.netNames(), ix = names.map(n => nn.indexOf(n));
  assert.ok(ix.every(k => k >= 0), `nets ${names} in ${nn}`);
  e.setSampler(Int32Array.from(ix), new Uint32Array(0), 1e-300);
  const f0 = e.frame(), w = [[f0.t, ...ix.map(k => f0.nodeV[k])]], W = ix.length + 1, wl = [], wd = [];
  while (w[w.length - 1][0] < stop) {
    const r = e.advance(Math.max(stop / 100, dt * 50), 1e9);
    for (const d of r.diags ?? []) wd.push(d.code);
    for (const l of e.takeLogs?.() ?? []) wl.push(String(l.text));
    const n = e.sampledLen(), b = new Float64Array(n); e.takeSamples(b);
    for (let k = 0; k < n; k += W) w.push(Array.from(b.subarray(k, k + W)));
    if (r.stopped) break;
  }
  const wx = e.frame().extra, ids = [...e.partIds()];
  e.free();
  const j = new JsEngine();
  const ld = j.load(structuredClone(doc));
  assert.deepEqual(ld.filter(x => x.severity === 'error' || x.code === 'E_MODEL'), [], 'JS load');
  j.setDt(dt);
  const keys = names.map(n => doc.labels.find(l => l.name === n).at.join(','));
  const row = () => { const f = j.frame(); return [f.t, ...keys.map(k => f.nodeV[f.netOfPoint.get(k)])]; };
  const js = [row()], jl = [], jd = [];
  j.onStep = () => js.push(row());
  while (js[js.length - 1][0] < stop) {
    const r = j.advance(Math.max(stop / 100, dt * 50), 1e9);
    jd.push(...r.diags.map(d => d.code));
    for (const l of j.takeLogs()) jl.push(l.text);
    assert.ok(!r.halted, JSON.stringify(r.diags));
  }
  const extraOf = id => { const k = ids.indexOf(id); return Array.isArray(wx) ? wx[k] : wx?.[id]; };
  return { w, js, wl, jl, wd, jd, wextra: extraOf, jextra: id => j.frame().extra?.[id] };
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
/** the largest |JS - WASM| of column k at the WASM step times */
function worst(j, w, k) {
  let m = 0;
  for (const r of w) if (r[0] <= j[j.length - 1][0]) m = Math.max(m, Math.abs(at(j, r[0], k) - r[k]));
  return m;
}

test('can: a dominant bit puts v_dom across the 60 ohm bus (v_dom (110 / 60) through 50 ohm into 60 || 50 k), RXD follows tpd later, as the WASM engine', { skip: noWasm }, () => {
  const doc = circuit('can', [
    ['VCC', 'vdc', ['VCC', '0'], { v: 5 }],
    ['VTX', 'vpulse', ['TXD', '0'], { v1: 5, v2: 0, delay: 1e-6, rise: 1e-8, fall: 1e-8, width: 2e-6, period: 5e-6 }],
    ['U1', 'can', ['TXD', '0', 'VCC', 'RX1', 'VR1', 'CANL', 'CANH', '0'], { v_dom: 2, tpd: 1e-7 }, '5v'],
    ['U2', 'can', ['VCC', '0', 'VCC', 'RX2', 'VR2', 'CANL', 'CANH', '0'], { v_dom: 2, tpd: 1e-7 }, '5v'],
    ['RT1', 'res', ['CANH', 'CANL'], { r: 120 }], ['RT2', 'res', ['CANH', 'CANL'], { r: 120 }],
  ], { dt: 1e-9 });
  const names = ['CANH', 'CANL', 'RX2', 'VR2'];
  const { w, js } = runs(doc, 4e-6, names);
  // dominant: the source v_dom' = 2 x 110 / 60 behind 2 x 25 ohm into the terminations and the receiver's two 25 k legs
  const rl = 1 / (1 / 60 + 1 / 50e3), vd = 2 * 110 / 60 * rl / (rl + 50);
  assert.ok(Math.abs(at(js, 2.5e-6, 1) - at(js, 2.5e-6, 2) - vd) < 1e-9, `vdiff ${at(js, 2.5e-6, 1) - at(js, 2.5e-6, 2)} vs ${vd}`);
  // recessive: both lines at VCC / 2, VREF at VCC / 2, RXD high
  assert.ok(Math.abs(at(js, 0.5e-6, 1) - 2.5) < 1e-9 && Math.abs(at(js, 0.5e-6, 2) - 2.5) < 1e-9);
  assert.ok(Math.abs(at(js, 0.5e-6, 4) - 2.5) < 1e-6 && at(js, 0.5e-6, 3) > 4.99);
  // RXD of the receiver low tpd after the bus turned dominant (the input crossed at 1.005 us, the lines move at +100 ns)
  assert.ok(at(js, 1.3e-6, 3) < 0.01 && at(js, 1.2e-6, 3) > 4.9, `RX2 ${at(js, 1.2e-6, 3)} ${at(js, 1.3e-6, 3)}`);
  for (let k = 1; k <= names.length; k++) assert.ok(worst(js, w, k) < 1e-9, `${names[k - 1]} off WASM by ${worst(js, w, k)}`);
});

test('chip rtc: 23:59:58 on 31.12.99 written, read 2.2 s later as 00:00:00 on Saturday 1.1.00, as the WASM engine', { skip: noWasm }, () => {
  const code = 'bus RTC i2c SDA SCL 100kHz\nsend RTC 0x68 0 0x58 0x59 0x23 0x01 0x31 0x12 0x99\nwait 2200ms\nsend RTC 0x68 0\nread RTC 0x68 7 into t\nprint "t" RTC.byte(0) RTC.byte(1) RTC.byte(2) RTC.byte(3) RTC.byte(4) RTC.byte(5) RTC.byte(6)\nsend RTC 0x68 8 0x5A\nsend RTC 0x68 8\nread RTC 0x68 1 into r\nprint "ram" RTC.byte(0)\n';
  const doc = circuit('rtc', [supply, mcu('U1', ['SDA', 'SCL'], code), ['R1', 'res', ['SDA', 'VDD'], { r: 4700 }], ['R2', 'res', ['SCL', 'VDD'], { r: 4700 }],
    ['U2', 'chip', ['', 'VDD', '', '', '0', 'VDD', 'SDA', 'SCL'], {}, 'rtc']], { dt: 1e-4 });
  const r = runs(doc, 2.3, ['SDA', 'SCL']);
  // BCD bytes printed as numbers: 0x00 0x00 0x00, day 2 (0x02), date 0x01, month 0x01, year 0x00
  assert.deepEqual(r.wl, ['t 0 0 0 2 1 1 0', 'ram 90']);
  assert.deepEqual(r.jl, r.wl);
  assert.deepEqual(r.jd, r.wd);
  for (const k of [1, 2]) assert.ok(worst(r.js, r.w, k) < 1e-9, `off WASM by ${worst(r.js, r.w, k)}`);
  const jx = r.jextra('U2'), wx = r.wextra('U2');
  for (const k of ['seconds', 'minutes', 'hours']) assert.equal(jx[k], wx[k], k);
});

test('chip eeprom: a page write NACKs its address during the 5 ms write cycle, then reads back, as the WASM engine', { skip: noWasm }, () => {
  const code = 'bus E i2c SDA SCL 100kHz\nsend E 0x50 0x10 0x11 0x22 0x33\nsend E 0x50 0x10\nwait 6ms\nsend E 0x50 0x10\nread E 0x50 3 into t\nprint "rd" E.byte(0) E.byte(1) E.byte(2)\n';
  const doc = circuit('ee', [supply, mcu('U1', ['SDA', 'SCL'], code), ['R1', 'res', ['SDA', 'VDD'], { r: 4700 }], ['R2', 'res', ['SCL', 'VDD'], { r: 4700 }],
    ['U2', 'chip', ['0', '0', '0', '0', 'SDA', 'SCL', '0', 'VDD'], {}, 'eeprom']], { dt: 1e-5 });
  const r = runs(doc, 12e-3, ['SDA', 'SCL']);
  assert.deepEqual(r.wl, ['rd 17 34 51']);
  assert.ok(r.wd.includes('W_MCU_BUS'), r.wd.join(' '));
  assert.deepEqual(r.jl, r.wl);
  assert.deepEqual(r.jd, r.wd);
  for (const k of [1, 2]) assert.ok(worst(r.js, r.w, k) < 1e-9, `off WASM by ${worst(r.js, r.w, k)}`);
});

test('chip spi_flash: JEDEC ID EF 40 15, BUSY after a page program, the bytes read back, as the WASM engine', { skip: noWasm }, () => {
  const code = 'bus F spi SCK MOSI MISO CS 1MHz\nsend F 0x9F 0 0 0 into r\nprint "id" F.byte(1) F.byte(2) F.byte(3)\nsend F 0x06\nsend F 0x02 0 0 0x10 0xAA 0x55\nsend F 0x05 0 into r\nprint "st" F.byte(1)\nwait 1ms\nsend F 0x03 0 0 0x10 0 0 into r\nprint "rd" F.byte(4) F.byte(5)\n';
  const doc = circuit('fl', [supply, mcu('U1', ['SCK', 'MOSI', 'MISO', 'CS'], code), ['RC', 'res', ['CS', 'VDD'], { r: 10e3 }],
    ['U2', 'chip', ['CS', 'MISO', 'VDD', '0', 'MOSI', 'SCK', 'VDD', 'VDD'], {}, 'spi_flash']], { dt: 1e-6 });
  const r = runs(doc, 1.2e-3, ['MISO', 'SCK']);
  assert.deepEqual(r.wl, ['id 239 64 21', 'st 1', 'rd 170 85']);
  assert.deepEqual(r.jl, r.wl);
  assert.deepEqual(r.jd, r.wd);
  for (const k of [1, 2]) assert.ok(worst(r.js, r.w, k) < 1e-9, `off WASM by ${worst(r.js, r.w, k)}`);
});

test('chip generic: idd tanh(V / 0.3) from each supply pin, 1 GOhm on the others, a 50 k pull-up, as the WASM engine', { skip: noWasm }, () => {
  const doc = circuit('gen', [supply, ['U2', 'chip', ['VDD', '0', 'A', 'B'], { pinout: 'VCC:l GND:l IN:r EN:r', pullups: 'EN', idd: 2e-3 }, 'generic']], { dt: 1e-6 });
  const r = runs(doc, 1e-5, ['A', 'B']);
  // each input pin: 1 GOhm to GND, the ESD clamps (IS 1e-14, n 1, 1 pS across and the engine's gmin 1 pS) to VDD and GND,
  // B a 50 k pull-up; the pin voltage solved from KCL by bisection
  const VT = 1.38064852e-23 / 1.6021766208e-19 * 300.15;
  const led = v => (v < -5 * VT ? -1e-14 : 1e-14 * (Math.exp(v / VT) - 1)) + 2e-12 * v;
  const kcl = (v, rp) => -led(v - 3.3) + led(-v) - v * 1e-9 + (rp ? (3.3 - v) / rp : 0);
  const solve = rp => { let lo = 0, hi = 3.3; for (let k = 0; k < 200; k++) { const m = 0.5 * (lo + hi); if (kcl(m, rp) > 0) lo = m; else hi = m; } return lo; };
  assert.ok(Math.abs(at(r.js, 1e-5, 1) - solve(0)) < 1e-9, `A ${at(r.js, 1e-5, 1)} vs ${solve(0)}`);
  assert.ok(Math.abs(at(r.js, 1e-5, 2) - solve(50e3)) < 1e-9, `B ${at(r.js, 1e-5, 2)} vs ${solve(50e3)}`);
  for (const k of [1, 2]) assert.ok(worst(r.js, r.w, k) < 1e-9, `off WASM by ${worst(r.js, r.w, k)}`);
  assert.ok(Math.abs(r.jextra('U2').idd - 2e-3 * Math.tanh(3.3 / 0.3)) < 1e-12);
});

/** a 12 V to 3.3 V buck around buckic: L 10 uH, 47 uF, the divider 31.6 k / 10 k, a 6.6 ohm load */
const buck = (variant, p, en, extra = []) => circuit('buck', [
  ['VIN', 'vdc', ['VIN', '0'], { v: 12 }], en,
  ['U1', 'buckic', variant === 'sync' ? ['VIN', 'SW', '0', 'FB', 'EN', 'BST', 'PG'] : ['VIN', 'SW', '0', 'FB', 'EN', 'BST'], { vref: 0.8, fsw: 5e5, ilim: 3, ss_time: 1e-3, ...p }, variant],
  ['CB', 'cap', ['BST', 'SW'], { c: 1e-7 }], ['L1', 'ind', ['SW', 'VOUT'], { l: 1e-5 }], ['CO', 'cap', ['VOUT', '0'], { c: 4.7e-5 }],
  ['R1', 'res', ['VOUT', 'FB'], { r: 31600 }], ['R2', 'res', ['FB', '0'], { r: 10000 }], ['RL', 'res', ['VOUT', '0'], { r: 6.6 }], ...extra,
], { dt: 2e-8 });

test('buckic averaged: EN at 0.2 ms soft-starts vref over 1 ms, then V(FB) settles to vref (1 nS leak aside) and VOUT = vref (1 + R1 / R2), as the WASM engine', { skip: noWasm }, () => {
  const doc = buck('async', {}, ['VE', 'vpulse', ['EN', '0'], { v1: 0, v2: 5, delay: 2e-4, rise: 1e-6, fall: 1e-6, width: 1, period: 2 }]);
  doc.sim.dt = 1e-6;
  const r = runs(doc, 20e-3, ['FB', 'VOUT', 'SW']);
  assert.ok(Math.abs(at(r.js, 0.15e-3, 2)) < 1e-3, `off before EN: ${at(r.js, 0.15e-3, 2)}`);
  for (const k of [1, 2, 3]) assert.ok(worst(r.js, r.w, k) < 1e-6, `off WASM by ${worst(r.js, r.w, k)}`);
  // during the soft start FB rises behind the ramp vref (t - 0.2 ms) / 1 ms (the integrator's lag)
  for (const t of [0.4e-3, 0.7e-3, 1e-3]) { const f = at(r.js, t, 1); assert.ok(f > 0 && f < 0.8 * (t - 0.2e-3) / 1e-3, `FB ${f} at ${t}`); }
  const fb = at(r.js, 20e-3, 1), vo = at(r.js, 20e-3, 2);
  assert.ok(Math.abs(fb - 0.8) < 1e-5, `FB ${fb}`);
  assert.ok(Math.abs(vo - fb * (31600 + 10000) / 10000) < 1e-6, `VOUT ${vo}`);
  for (const k of [1, 2, 3]) assert.ok(worst(r.js, r.w, k) < 1e-6, `off WASM by ${worst(r.js, r.w, k)}`);
});

test('buckic sync ripple: peak current mode at fsw 500 kHz with the dead time, PG released above 0.92 vref, as the WASM engine', { skip: noWasm }, () => {
  const doc = buck('sync', { ripple: 1, deadtime: 2e-8 }, ['VE', 'vdc', ['EN', '0'], { v: 5 }], [['RP', 'res', ['PG', 'VIN'], { r: 100e3 }]]);
  const r = runs(doc, 0.2e-3, ['SW', 'VOUT', 'FB', 'PG']);
  const rises = R => R.filter((x, i) => i > 0 && x[0] > 0.1e-3 && x[0] <= 0.2e-3 && R[i - 1][1] < 6 && x[1] >= 6).length;
  assert.equal(rises(r.js), 50, `SW rising edges in 0.1 ms: ${rises(r.js)}`);
  assert.equal(rises(r.w), 50);
  assert.ok(at(r.js, 0.2e-3, 4) > 11.9, `PG ${at(r.js, 0.2e-3, 4)}`);
  // the first cycle step for step: the engines then part where Newton's halving of a reversing update (engine.rs newton,
  // JsEngine stepOnce) is decided by the sign of a sum that is round-off in both (-2e-19 A^2 from the inductor current at
  // 2.0035 us): JS halves the 12.5 V rise of SW and cuts that step, WASM takes it whole; the edges, the output and PG agree
  const w1 = r.w.filter(x => x[0] <= 2.0e-6), j1 = r.js.filter(x => x[0] <= 2.0e-6 + 1e-15);
  for (const k of [1, 2, 3, 4]) assert.ok(worst(j1, w1, k) < 1e-9, `${k} off WASM in the first cycle by ${worst(j1, w1, k)}`);
  assert.ok(worst(r.js, r.w, 2) < 1e-3 && worst(r.js, r.w, 3) < 1e-4 && worst(r.js, r.w, 4) < 1e-6, `VOUT ${worst(r.js, r.w, 2)} FB ${worst(r.js, r.w, 3)} PG ${worst(r.js, r.w, 4)}`);
});
}

// ------------------------------------------------------------------ group D: servo, stepper, hbridge2, stepdrv
{

const P = (id, type, pins, p = {}, extra = {}) => ({ id, type, pins, p, ...extra });
/** a part whose pins sit on a row of points, each joined to the net named in `nets` by a label ('0' = ground, '' open) */
let row = 0;
function rowPart(id, type, nets, p = {}, extra = {}) {
  const y = 10 * row++, pins = nets.map((_, k) => [2 * k, y]);
  return { part: P(id, type, pins, p, extra), labels: nets.flatMap((n, k) => (n && n !== '0' ? [[n, pins[k]]] : [])), gnd: nets.flatMap((n, k) => (n === '0' ? [pins[k]] : [])) };
}
function netDoc(name, dt, pieces) {
  const parts = pieces.map(x => x.part), labels = pieces.flatMap(x => x.labels);
  pieces.flatMap(x => x.gnd).forEach((pt, k) => parts.push(P(`GX${k}`, 'gnd', [pt])));
  return { bsc: 1, name, sim: { dt }, parts, wires: [], labels: labels.map(([n, at]) => ({ name: n, at })), probes: [] };
}

/** Every accepted JS step to `stop`: [t, V(net)..., I(part pin)...] and the last frame */
function jsRun(d, stop, nets, pins = []) {
  const e = new JsEngine();
  const diags = e.load(structuredClone(d));
  assert.deepEqual(diags.filter(x => x.severity === 'error' || x.code === 'E_MODEL' || x.code === 'W_OP' || x.code === 'W_DC_CYCLE'), [], 'JS load');
  e.setDt(d.sim.dt);
  const keys = nets.map(n => d.labels.find(l => l.name === n).at.join(','));
  const ix = pins.map(([id, k]) => [d.parts.findIndex(p => p.id === id), k]);
  const rw = () => { const f = e.frame(); return [f.t, ...keys.map(k => f.nodeV[f.netOfPoint.get(k)]), ...ix.map(([i, k]) => f.pinI[i][k])]; };
  const out = [rw()], warn = [];
  e.onStep = () => out.push(rw());
  while (out[out.length - 1][0] < stop) { const r = e.advance(d.sim.dt * 50, 60000); assert.ok(!r.halted, JSON.stringify(r.diags)); warn.push(...r.diags); }
  return { rows: out, frame: e.frame(), warn };
}
/** Every accepted WASM step to `stop`, the same rows, and the last frame */
function wasmRun(d, stop, nets, pins = []) {
  const e = new wasm.Engine(JSON.stringify(d));
  e.setDt(d.sim.dt);
  const nn = e.netNames(), ix = nets.map(n => nn.indexOf(n));
  assert.ok(ix.every(k => k >= 0), `nets ${nets} in ${nn}`);
  const pp = pins.map(([id, k]) => d.parts.findIndex(p => p.id === id) | (k << 24));
  e.setSampler(Int32Array.from(ix), Uint32Array.from(pp), 1e-300);
  const f0 = e.frame(), out = [[f0.t, ...ix.map(k => f0.nodeV[k]), ...pins.map(([id, k]) => f0.pinI[d.parts.findIndex(p => p.id === id)][k])]], w = ix.length + pp.length + 1;
  while (out[out.length - 1][0] < stop) {
    e.advance(d.sim.dt * 50, 1e9);
    const n = e.sampledLen(), b = new Float64Array(n); e.takeSamples(b);
    for (let j = 0; j < n; j += w) out.push(Array.from(b.subarray(j, j + w)));
  }
  const frame = e.frame(), extra = JSON.parse(JSON.stringify(frame.extra));
  e.free();
  return { rows: out, frame: { t: frame.t, extra } };
}
/** column k of rows r at time t (linear between steps) */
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
/** the times column k crosses lvl (linear between steps), up (dir 1) or down (-1) */
const cross = (r, lvl, k = 1, dir = 1) => { const o = []; for (let i = 1; i < r.length; i++) { const a = (r[i - 1][k] - lvl) * dir, b = (r[i][k] - lvl) * dir; if (a < 0 && b >= 0) o.push(r[i - 1][0] + (r[i][0] - r[i - 1][0]) * a / (a - b)); } return o; };

test('servo: a 1.5 ms pulse every 20 ms sets the target (pw - pw_min) / (pw_max - pw_min) 180 deg, the horn reaches it, the supply current as the WASM engine', { skip: noWasm }, () => {
  row = 0;
  const d = netDoc('servo', 1e-5, [
    rowPart('VC', 'vdc', ['VCC', '0'], { v: 5 }),
    rowPart('VS', 'vpulse', ['SIG', '0'], { v1: 0, v2: 5, delay: 1e-3, rise: 1e-7, fall: 1e-7, width: 1.5e-3, period: 20e-3 }),
    rowPart('M1', 'servo', ['SIG', 'VCC', '0'], { angle: 0 }),
  ]);
  const stop = 0.25, pins = [['M1', 1]], j = jsRun(d, stop, ['SIG'], pins), w = wasmRun(d, stop, ['SIG'], pins);
  // the pulse is measured between the 1.5 V crossings: 0.3 of the rise in, 0.7 of the fall out
  const pw = 1.5e-3 + 0.7e-7 + 0.7e-7, target = (pw - 1e-3) / 1e-3 * 180;
  // (the crossings are located to the engines' event tolerance: 1e-3 deg is 5.6 ns of pulse)
  assert.ok(Math.abs(j.frame.extra.M1.target - target) < 1e-3, `target ${j.frame.extra.M1.target} vs ${target}`);
  assert.ok(Math.abs(j.frame.extra.M1.target - w.frame.extra.M1.target) < 1e-9, `target JS ${j.frame.extra.M1.target} WASM ${w.frame.extra.M1.target}`);
  // the horn is at the target (600 deg/s, then within 10 deg the 16.7 ms approach), as WASM's at its own end time
  assert.ok(Math.abs(j.frame.extra.M1.angle - target) < 0.05, `angle ${j.frame.extra.M1.angle}`);
  assert.ok(Math.abs(j.frame.extra.M1.angle - w.frame.extra.M1.angle) < 1e-3, `angle JS ${j.frame.extra.M1.angle} WASM ${w.frame.extra.M1.angle}`);
  // the supply current (i_idle + i_stall err / 10 while it moves): every WASM step
  const [di, when] = worstAt(j.rows, w.rows, 2, stop);
  assert.ok(di < 1e-9, `I(M1 vcc) ${di} A apart at ${when}`);
  assert.ok(Math.abs(at(j.rows, 0.05, 2) - (6e-3 + 0.8) * Math.tanh(5 / 0.2)) < 1e-9, `moving at full stall current ${at(j.rows, 0.05, 2)}`);
});

test('stepper bipolar: phase A then phase B at 1 A turns the rotor one full step, 1.8 deg (te = 50 theta from 0 to pi / 2), the winding currents with their back-EMF as the WASM engine', { skip: noWasm }, () => {
  row = 0;
  const d = netDoc('stepper', 2e-5, [
    rowPart('VA', 'vpulse', ['AP', '0'], { v1: 12, v2: 0, delay: 5e-3, rise: 1e-6, fall: 1e-6, width: 1, period: 2 }),
    rowPart('VB', 'vpulse', ['BP', '0'], { v1: 0, v2: 12, delay: 5e-3, rise: 1e-6, fall: 1e-6, width: 1, period: 2 }),
    rowPart('M1', 'stepper', ['AP', '0', 'BP', '0'], { r_phase: 12, l_phase: 5e-3, i_rated: 1 }, { variant: 'bipolar' }),
  ]);
  const stop = 0.06, pins = [['M1', 0], ['M1', 2]], j = jsRun(d, stop, ['AP'], pins), w = wasmRun(d, stop, ['AP'], pins);
  // the same steps as the WASM engine: the currents at every one of them
  assert.ok(j.rows.length > 500);
  for (let k = 0; k < j.rows.length - 1; k++) assert.ok(Math.abs(j.rows[k][0] - w.rows[k][0]) <= 1e-9 * w.rows[k][0], `step ${k}: JS ${j.rows[k][0]} WASM ${w.rows[k][0]}`);
  for (const k of [2, 3]) { const [di, when] = worstAt(j.rows, w.rows, k, stop); assert.ok(di < 1e-9, `winding ${k - 1} ${di} A apart at ${when}`); }
  // held at theta = 0 by phase A (1 A at the DC point), then one full step to 360 / 200 deg on phase B
  assert.ok(Math.abs(at(j.rows, 0, 2) - 1) < 1e-9, `iA(0) ${at(j.rows, 0, 2)}`);
  assert.ok(Math.abs(j.frame.extra.M1.angle - 1.8) < 1e-3, `angle ${j.frame.extra.M1.angle}`);
  assert.equal(j.frame.extra.M1.step, 1);
  // the rotor swings past the step while it settles: its back-EMF moves the phase B current off 1 A
  const ib = j.rows.filter(r => r[0] > 6e-3 && r[0] < 2e-2).map(r => r[3]);
  assert.ok(Math.max(...ib) - Math.min(...ib) > 0.05, 'back-EMF on phase B');
});

test('stepper unipolar5: wave drive through 20 ohm low sides, the four half windings and the rotor as the WASM engine', { skip: noWasm }, () => {
  row = 0;
  const lo = (id, net, delay) => rowPart(id, 'vpulse', [net, '0'], { v1: 5, v2: 0, delay, rise: 1e-6, fall: 1e-6, width: 5e-3, period: 20e-3 });
  const d = netDoc('uni5', 1e-5, [
    rowPart('VC', 'vdc', ['COM', '0'], { v: 5 }), lo('V1', 'D1', 0), lo('V2', 'D2', 5e-3), lo('V3', 'D3', 10e-3), lo('V4', 'D4', 15e-3),
    rowPart('R1', 'res', ['D1', 'A1'], { r: 20 }), rowPart('R2', 'res', ['D2', 'B1'], { r: 20 }), rowPart('R3', 'res', ['D3', 'A2'], { r: 20 }), rowPart('R4', 'res', ['D4', 'B2'], { r: 20 }),
    rowPart('M1', 'stepper', ['COM', 'A1', 'B1', 'A2', 'B2'], { r_phase: 50, i_rated: 0.1, steps: 32, t_hold: 5.4e-4, t_detent: 5e-5, l_phase: 0.03, j: 1.5e-8, b: 4e-6 }, { variant: 'unipolar5' }),
  ]);
  const stop = 0.06, nets = ['A1', 'B1', 'A2', 'B2'], j = jsRun(d, stop, nets), w = wasmRun(d, stop, nets);
  for (let k = 0; k < j.rows.length - 1; k++) assert.ok(Math.abs(j.rows[k][0] - w.rows[k][0]) <= 1e-9 * w.rows[k][0], `step ${k}: JS ${j.rows[k][0]} WASM ${w.rows[k][0]}`);
  for (let k = 1; k <= 4; k++) { const [dv, when] = worstAt(j.rows, w.rows, k, stop); assert.ok(dv < 1e-8, `V(${nets[k - 1]}) ${dv} V apart at ${when}`); }
  // the rotor runs away from the wave drive (j 1.5e-8, light load): it has turned by about 100 deg at 60 ms, the step
  // count of both engines the same
  assert.equal(j.frame.extra.M1.step, w.frame.extra.M1.step);
  assert.ok(j.frame.extra.M1.angle > 90 && j.frame.extra.M1.angle < 110, `angle ${j.frame.extra.M1.angle}`);
});

test('hbridge2 in_in: AIN1 high drives AOUT1 to VM and AOUT2 to GND through ron / 2 each (12 V into 10 ohm + 0.36 ohm), the high side closes the dead time after the input, as the WASM engine', { skip: noWasm }, () => {
  row = 0;
  const d = netDoc('hb', 1e-7, [
    rowPart('VM', 'vdc', ['VM', '0'], { v: 12 }), rowPart('VS', 'vdc', ['SLP', '0'], { v: 3.3 }),
    rowPart('VI', 'vpulse', ['IN1', '0'], { v1: 0, v2: 3.3, delay: 1e-6, rise: 1e-8, fall: 1e-8, width: 4e-6, period: 10e-6 }),
    rowPart('U1', 'hbridge2', ['IN1', '0', '0', '0', 'O1', 'O2', '', '', 'VM', '0', 'SLP'], {}, { variant: 'in_in' }),
    rowPart('RL', 'res', ['O1', 'O2'], { r: 10 }),
  ]);
  const stop = 2e-5, nets = ['O1', 'O2'], j = jsRun(d, stop, nets), w = wasmRun(d, stop, nets);
  for (const k of [1, 2]) { const [dv, when] = worstAt(j.rows, w.rows, k, stop); assert.ok(dv < 1e-6, `V(${nets[k - 1]}) ${dv} V apart at ${when}`); }
  const i = 12 / (10 + 0.36);
  assert.ok(Math.abs(at(j.rows, 4e-6, 1) - (12 - 0.18 * i)) < 1e-6 && Math.abs(at(j.rows, 4e-6, 2) - 0.18 * i) < 1e-6, `${at(j.rows, 4e-6, 1)} ${at(j.rows, 4e-6, 2)}`);
  // the input's 1.4 V crossing, then the dead time 200 ns, then the 20 ns move of the switch (log-linear, the mid point)
  const uj = cross(j.rows, 9, 1), uw = cross(w.rows, 9, 1);
  assert.equal(uj.length, uw.length); assert.ok(uj.length >= 2);
  for (let k = 0; k < uj.length; k++) assert.ok(Math.abs(uj[k] - uw[k]) < 1e-11, `edge ${k}: JS ${uj[k]} WASM ${uw[k]}`);
  const tin = 1e-6 + 1.4 / 3.3 * 1e-8;
  assert.ok(uj[0] > tin + 2e-7 && uj[0] < tin + 2.2e-7, `make at ${uj[0]}`);
});

test('hbridge2: a 1 ohm load draws 8.8 A, over ilim 2 A: the bridge shuts off for 1.6 ms (W_RATING) and retries, as the WASM engine', { skip: noWasm }, () => {
  row = 0;
  const d = netDoc('hbocp', 1e-6, [
    rowPart('VM', 'vdc', ['VM', '0'], { v: 12 }), rowPart('VS', 'vdc', ['ON', '0'], { v: 3.3 }),
    rowPart('U1', 'hbridge2', ['ON', '0', '0', '0', 'O1', 'O2', '', '', 'VM', '0', 'ON'], {}, { variant: 'in_in' }),
    rowPart('RL', 'res', ['O1', 'O2'], { r: 1 }),
  ]);
  const stop = 4e-3, j = jsRun(d, stop, ['O1']), w = wasmRun(d, stop, ['O1']);
  const [dv, when] = worstAt(j.rows, w.rows, 1, stop);
  assert.ok(dv < 1e-6, `V(O1) ${dv} V apart at ${when}`);
  const rat = j.warn.filter(x => x.code === 'W_RATING');
  assert.equal(rat.length, 1);
  assert.match(rat[0].message, /^U1 output current \(overcurrent shutdown\) 8\.\d+ A exceeds ilim = 2 A\.$/);
  // off from the first step (the DC point closes the switches): O1 coasts at mid supply, the retries 1.6 ms apart each
  // drive it for a moment and trip again
  assert.ok(Math.abs(at(j.rows, 1e-3, 1) - 6) < 1e-3, `${at(j.rows, 1e-3, 1)}`);
  // each retry: the high side starts to close after the dead time and trips during its 20 ns move
  const moves = []; for (const r of j.rows) if (Math.abs(r[1] - 6) > 0.05 && (!moves.length || r[0] - moves[moves.length - 1] > 1e-4)) moves.push(r[0]);
  // (the first at the start: the DC point drives the load, the first step trips): OCP_RETRY 1.6 ms + the dead time apart
  assert.equal(moves.length, 3, `moves at ${moves}`);
  for (const k of [1, 2]) assert.ok(Math.abs(moves[k] - moves[k - 1] - 1.6e-3 - 2e-7) < 1e-7, `retries at ${moves}`);
});

test('stepdrv a4988: full steps, each STEP moves the phase currents along ilim (cos, sin) of 45 deg + 90 deg per step over toff, into 2.8 ohm windings, as the WASM engine', { skip: noWasm }, () => {
  row = 0;
  const d = netDoc('a4988', 1e-6, [
    rowPart('VMOT', 'vdc', ['VMOT', '0'], { v: 12 }), rowPart('VDD', 'vdc', ['VDD', '0'], { v: 5 }),
    rowPart('VST', 'vpulse', ['STEP', '0'], { v1: 0, v2: 5, delay: 1e-3, rise: 1e-7, fall: 1e-7, width: 1e-4, period: 1e-3 }),
    rowPart('U1', 'stepdrv', ['0', '0', '0', '0', 'VDD', 'VDD', 'STEP', 'VDD', 'VMOT', '0', 'A1', 'B1', 'A2', 'B2', 'VDD', '0'], { ilim: 1 }, { variant: 'a4988' }),
    rowPart('RA', 'res', ['A1', 'B1'], { r: 2.8 }), rowPart('RB', 'res', ['A2', 'B2'], { r: 2.8 }),
  ]);
  const stop = 3.5e-3, pins = [['RA', 0], ['RB', 0]], j = jsRun(d, stop, ['A1'], pins), w = wasmRun(d, stop, ['A1'], pins);
  for (const k of [2, 3]) { const [di, when] = worstAt(j.rows, w.rows, k, stop); assert.ok(di < 1e-7, `phase ${k - 1} ${di} A apart at ${when}`); }
  // the 10 kOhm Norton output of the bridge: i = it - 1e-4 V(winding), V = 2.8 i (the common-mode reference carries no
  // winding current)
  // and the body-diode knees at +-(VMOT + 0.7 V), 0.1 V wide: the fixed point of i = it - (knee(2.8 i - 12.7) -
  // knee(-2.8 i - 12.7)) / 0.5 - 1e-4 2.8 i
  const knee = x => 0.5 * (x + Math.sqrt(x * x + 0.01)), c = Math.SQRT1_2;
  const ic = it => { let i = it; for (let k = 0; k < 50; k++) i = it - (knee(2.8 * i - 12.7) - knee(-2.8 * i - 12.7)) / 0.5 - 1e-4 * 2.8 * i; return i; };
  assert.ok(Math.abs(at(j.rows, 0.9e-3, 2) - ic(c)) < 1e-9 && Math.abs(at(j.rows, 0.9e-3, 3) - ic(c)) < 1e-9, `45 deg ${at(j.rows, 0.9e-3, 2)}`);
  assert.ok(Math.abs(at(j.rows, 1.9e-3, 2) - ic(-c)) < 1e-9 && Math.abs(at(j.rows, 1.9e-3, 3) - ic(c)) < 1e-9, `135 deg ${at(j.rows, 1.9e-3, 2)}`);
  assert.ok(Math.abs(at(j.rows, 2.9e-3, 2) - ic(-c)) < 1e-9 && Math.abs(at(j.rows, 2.9e-3, 3) - ic(-c)) < 1e-9, `225 deg ${at(j.rows, 2.9e-3, 3)}`);
  assert.equal(j.frame.extra.U1.step, 3);
});

test('hbridge2 pwm_dir (TB6612): AIN1 high with PWMA pulses drives AO1 high and brakes it low between pulses (inputs against VCC / 2), as the WASM engine', { skip: noWasm }, () => {
  row = 0;
  const d = netDoc('tb6612', 1e-7, [
    rowPart('VM', 'vdc', ['VM', '0'], { v: 12 }), rowPart('VC', 'vdc', ['VCC', '0'], { v: 3.3 }),
    rowPart('VP', 'vpulse', ['PWM', '0'], { v1: 0, v2: 3.3, delay: 1e-6, rise: 1e-8, fall: 1e-8, width: 3e-6, period: 8e-6 }),
    rowPart('U1', 'hbridge2', ['VCC', '0', 'PWM', '0', '0', '0', 'VCC', 'O1', 'O2', '', '', 'VM', 'VCC', '0'], {}, { variant: 'pwm_dir' }),
    rowPart('RL', 'res', ['O1', 'O2'], { r: 10 }),
  ]);
  const stop = 2.4e-5, nets = ['O1', 'O2'], j = jsRun(d, stop, nets), w = wasmRun(d, stop, nets);
  for (const k of [1, 2]) { const [dv, when] = worstAt(j.rows, w.rows, k, stop); assert.ok(dv < 1e-6, `V(${nets[k - 1]}) ${dv} V apart at ${when}`); }
  const uj = cross(j.rows, 9, 1), uw = cross(w.rows, 9, 1);
  assert.equal(uj.length, 3); assert.equal(uw.length, 3);
  for (let k = 0; k < 3; k++) assert.ok(Math.abs(uj[k] - uw[k]) < 1e-11, `edge ${k}: JS ${uj[k]} WASM ${uw[k]}`);
  // between pulses both outputs low (short brake): no load current
  assert.ok(Math.abs(at(j.rows, 6e-6, 1)) < 1e-6 && Math.abs(at(j.rows, 6e-6, 2)) < 1e-6, `${at(j.rows, 6e-6, 1)}`);
});

test('stepdrv ripple (chopper): each bridge drives +-VMOT into an R-L winding, off for toff once the current reaches ilim cos 45 deg, as the WASM engine', { skip: noWasm }, () => {
  row = 0;
  const d = netDoc('chop', 1e-6, [
    rowPart('VMOT', 'vdc', ['VMOT', '0'], { v: 12 }), rowPart('VDD', 'vdc', ['VDD', '0'], { v: 5 }),
    rowPart('U1', 'stepdrv', ['0', '0', '0', '0', 'VDD', 'VDD', '0', 'VDD', 'VMOT', '0', 'A1', 'B1', 'A2', 'B2', 'VDD', '0'], { ilim: 1, ripple: 1, toff: 20e-6 }, { variant: 'a4988' }),
    rowPart('RA', 'res', ['A1', 'MA'], { r: 2.8 }), rowPart('LA', 'ind', ['MA', 'B1'], { l: 3e-3 }),
    rowPart('RB', 'res', ['A2', 'MB'], { r: 2.8 }), rowPart('LB', 'ind', ['MB', 'B2'], { l: 3e-3 }),
  ]);
  const stop = 2e-3, pins = [['RA', 0], ['RB', 0]], j = jsRun(d, stop, ['A1'], pins), w = wasmRun(d, stop, ['A1'], pins);
  for (const k of [2, 3]) { const [di, when] = worstAt(j.rows, w.rows, k, stop); assert.ok(di < 1e-6, `phase ${k - 1} ${di} A apart at ${when}`); }
  // the chopper holds the current in a band from the target down by the toff decay
  const late = j.rows.filter(r => r[0] > 1e-3).map(r => r[2]);
  assert.ok(Math.max(...late) < Math.SQRT1_2 * 1.01 && Math.min(...late) > 0.6, `band ${Math.min(...late)} ${Math.max(...late)}`);
});
}
