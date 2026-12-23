// The JS fallback live engine's MCU and display work of beta J3 (j2/): the dac's static errors (blocks.rs StaticErr) in
// closed form and against WASM, the mcu without a program in the MCU language (models_b.rs Gpio modes, a Rhai program on a
// pinmap through ctrl.rs), the MCU debugger (mcu_debug.rs) and the logic-analyzer channels (Device::digital) through the
// same calls the live core makes (engine/mcuDebugCore.ts, core.ts drain), and the displays hd44780, oled_spi, tft_spi and
// epaper (models_b_display.rs): framebuffer contents and timing against WASM (BSPICE_LIVE_PKG, else
// ui/src/engine/wasm/pkg; skipped without one).
// Run: node --test ui/tests/js-fallback-j3.test.mjs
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
const { McuDebugCore } = await vite.ssrLoadModule('/src/engine/mcuDebugCore.ts');

const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
const noWasm = wasm ? false : 'no WASM package (BSPICE_LIVE_PKG or ui/src/engine/wasm/pkg)';
const root = path.join(here, '..', '..');
const example = rel => JSON.parse(fs.readFileSync(path.join(root, 'examples', rel), 'utf8'));

/** A circuit from parts given as [id, type, [net names per pin], params, variant]: every pin at a point of its own with
 *  a label of its net; net '0' is ground (a gnd part on a label 0 point). */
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
const mcu = (id, nets, code, p = {}) => [id, 'mcu', ['VDD', '0', ...nets], { code, ...p }];
const supply = ['V1', 'vdc', ['VDD', '0'], { v: 3.3 }];

/** Both engines to `stop` at the circuit's step: Console lines, warnings, readouts and the node voltages of the labels at
 *  the end. The JS engine takes whole live steps as the live view does. */
function both(doc, stop) {
  const dt = doc.sim.dt;
  const e = new wasm.Engine(JSON.stringify(doc));
  e.setDt(dt);
  const wl = [], wd = [];
  for (let t = 0, n = 0; t < stop * (1 - 1e-9) && n < 100000; n++) {
    const r = e.advance(Math.min(stop / 50, stop - t), 1e9);
    t = r.t;
    for (const d of r.diags ?? []) wd.push(d);
    for (const l of e.takeLogs?.() ?? []) wl.push(String(l.text));
    if (r.stopped) break;
  }
  const fw = e.frame(), nn = e.netNames(), ids = [...e.partIds()];
  const W = { t: fw.t, logs: wl, diags: wd, v: {}, extra: {} };
  for (const l of doc.labels) { const k = nn.indexOf(l.name); if (k >= 0) W.v[l.name] = fw.nodeV[k]; }
  const ex = fw.extra;
  doc.parts.forEach(p => { const k = ids.indexOf(p.id); const x = Array.isArray(ex) ? ex[k] : ex?.[p.id]; if (x) W.extra[p.id] = { ...x }; });
  e.free();
  const j = new JsEngine();
  const ld = j.load(structuredClone(doc));
  const J = { t: 0, logs: [], diags: [], v: {}, extra: {}, load: ld };
  j.setDt(dt);
  let acc = 0;
  for (let n = 0; j.frame().t < stop * (1 - 1e-9) && n < 100000; n++) {
    acc += Math.min(stop / 50, stop - j.frame().t + dt);
    const a = j.advance(acc, 1e9);
    acc -= a.simTime;
    J.diags.push(...a.diags);
    for (const l of j.takeLogs()) J.logs.push(l.text);
    if (a.halted) break;
  }
  const f = j.frame();
  J.t = f.t;
  for (const l of doc.labels) { const k = f.netOfPoint.get(l.at.join(',')); if (k !== undefined) J.v[l.name] = f.nodeV[k]; }
  Object.assign(J.extra, f.extra ?? {});
  return { W, J };
}
/** Both engines sampled on every accepted step (the WASM sampler, the JS onStep), the label voltages interpolated at
 *  `times`: values at given instants, where the end times of two runs differ by a part of a step. */
function traces(doc, stop, names, times) {
  const dt = doc.sim.dt;
  const e = new wasm.Engine(JSON.stringify(doc));
  e.setDt(dt);
  const nn = e.netNames(), nets = names.map(n => nn.indexOf(n));
  e.setSampler(Int32Array.from(nets), new Uint32Array(0), 1e-300);
  const W = 1 + nets.length, buf = [];
  const f0 = e.frame();
  buf.push(f0.t, ...nets.map(k => f0.nodeV[k]));
  for (let t = 0, n = 0; t < stop && n < 100000; n++) { const r = e.advance(stop / 50, 1e9); t = r.t; const b = new Float64Array(e.sampledLen()); e.takeSamples(b); buf.push(...b); if (r.stopped) break; }
  e.free();
  const wt = [], wv = names.map(() => []);
  for (let k = 0; k + W <= buf.length; k += W) { wt.push(buf[k]); names.forEach((_, j) => wv[j].push(buf[k + 1 + j])); }
  const j = new JsEngine();
  j.load(structuredClone(doc));
  j.setDt(dt);
  const at = names.map(n => doc.labels.find(l => l.name === n).at.join(','));
  const jt = [], jv = names.map(() => []);
  const grab = () => { const f = j.frame(); jt.push(f.t); at.forEach((a, k) => jv[k].push(f.nodeV[f.netOfPoint.get(a)])); };
  grab();
  j.onStep = grab;
  let acc = 0;
  for (let n = 0; j.frame().t < stop && n < 100000; n++) { acc += stop / 50; const a = j.advance(acc, 1e9); acc -= a.simTime; if (a.halted) break; }
  const ip = (T, V, x) => { let lo = 0, hi = T.length - 1; while (hi - lo > 1) { const m = (lo + hi) >> 1; if (T[m] <= x) lo = m; else hi = m; } const u = (x - T[lo]) / ((T[hi] - T[lo]) || 1); return V[lo] + u * (V[hi] - V[lo]); };
  return times.map(x => names.map((_, k) => [ip(jt, jv[k], x), ip(wt, wv[k], x)]));
}
const near = (a, b, tol, what) => assert.ok(Math.abs(a - b) <= tol, `${what}: JS ${a}, WASM ${b} (${Math.abs(a - b)} > ${tol})`);
const codes = ds => ds.filter(d => /^W_MCU|^E_SCRIPT/.test(d.code)).map(d => `${d.code} ${d.message}`);


test('dac static errors (ofs_lsb, gain_err, inl, inl_curve, dnl): code (1 + gain) + offset + INL + DNL in LSB, in closed form and as WASM', { skip: noWasm }, () => {
  // blocks.rs StaticErr::dac: y = code (1 + gain_err / 100) + ofs_lsb + inl sin(pi code / 2^bits) + curve(code / 2^bits)
  // + dnl / 2 (2 frac(sin(12.9898 code + 78.233) 43758.5453) - 1), the output y vref / 2^bits through rout 1 ohm
  const err = { ofs_lsb: 0.5, gain_err: 2, inl: 0.3, inl_curve: [[1, 0.2], [0, 0], [0.5, -0.1]], dnl: 0.4 };
  const frac = x => x - Math.floor(x);
  // the curve: linear between its points sorted by x, flat beyond the ends
  const curve = (pts, x) => { const p = [...pts].sort((a, b) => a[0] - b[0]); if (x <= p[0][0]) return p[0][1]; for (let k = 1; k < p.length; k++) if (x <= p[k][0]) return p[k - 1][1] + (x - p[k - 1][0]) / (p[k][0] - p[k - 1][0]) * (p[k][1] - p[k - 1][1]); return p[p.length - 1][1]; };
  const lsb = (code, e) => {
    const f = code / 16;
    return code * (1 + (e.gain_err ?? 0) / 100) + (e.ofs_lsb ?? 0) + (e.inl ?? 0) * Math.sin(Math.PI * f) + (e.inl_curve ? curve(e.inl_curve, f) : 0)
      + (e.dnl ? 0.5 * e.dnl * (2 * frac(Math.sin(code * 12.9898 + 78.233) * 43758.5453) - 1) : 0);
  };
  const bitsOf = code => [0, 1, 2, 3].map(k => ((code >> k) & 1 ? 'H' : '0'));
  for (const [code, e] of [[11, err], [0, err], [15, err], [6, { ofs_lsb: -0.25 }], [9, { gain_err: -3 }], [5, { inl: 0.7 }], [13, { dnl: 1 }], [3, { inl_curve: [[0, 0.5], [1, -0.5]] }]]) {
    const dac = circuit('dac', [['V5', 'vdc', ['H', '0'], { v: 5 }], ['U1', 'dac', [...bitsOf(code), 'OUT', '0'], { bits: 4, vref: 5, ...e }], ['RL', 'res', ['OUT', '0'], { r: 1e6 }]]);
    const d = both(dac, 1e-4);
    assert.equal(d.J.extra.U1.code, code);
    const want = lsb(code, e);
    near(d.J.extra.U1.vout, want * 5 / 16, 1e-12, `vout closed form, code ${code} ${JSON.stringify(e)}`);
    near(d.J.v.OUT, want * 5 / 16 * 1e6 / (1e6 + 1), 1e-9, `V(OUT) closed form, code ${code}`);
    // the DNL hash multiplies sin by 43758.5453: Rust's correctly rounded sin and Math.sin (within 1 ulp, 1.1e-16 below 1)
    // can differ by 4.9e-12 there, and the product lands on the grid of h (one ulp 7.3e-12 below 65536): h differs by at
    // most 1.22e-11 and the output by dnl x that in LSB (code 11: sin 0.9353736980751971 correctly rounded,
    // 0.9353736980751972 by Math.sin). Everything else is the same arithmetic.
    const tol = 1e-15 + (e.dnl ?? 0) * 1.22e-11 * 5 / 16;
    near(d.J.extra.U1.vout, d.W.extra.U1.vout, tol, `vout WASM, code ${code}`);
    near(d.J.v.OUT, d.W.v.OUT, 1e-12 + tol, `V(OUT) WASM, code ${code}`);
  }
  // the offset holds from the start: code 0 at the DC point gives ofs_lsb vref / 2^bits without a second solve, and a
  // code that counts up through the static errors follows WASM at every instant
  const ramp = circuit('dac-ramp', [['V5', 'vdc', ['H', '0'], { v: 5 }], ['P0', 'vpulse', ['D0', '0'], { v1: 0, v2: 5, delay: 1e-5, rise: 1e-7, fall: 1e-7, width: 1e-5, period: 2e-5 }],
    ['P1', 'vpulse', ['D1', '0'], { v1: 0, v2: 5, delay: 2e-5, rise: 1e-7, fall: 1e-7, width: 2e-5, period: 4e-5 }],
    ['U1', 'dac', ['D0', 'D1', '0', 'H', 'OUT', '0'], { bits: 4, vref: 5, ...err }], ['RL', 'res', ['OUT', '0'], { r: 1e6 }]], { dt: 1e-7 });
  const r = traces(ramp, 8e-5, ['OUT'], Array.from({ length: 80 }, (_, k) => (k + 0.5) * 1e-6));
  r.forEach((row, i) => near(row[0][0], row[0][1], 1e-6, `V(OUT) at ${(i + 0.5)} us`));
  const j = new JsEngine(); j.load(structuredClone(ramp));
  const f = j.frame(), k = f.netOfPoint.get(ramp.labels.find(l => l.name === 'OUT').at.join(','));
  near(f.nodeV[k], lsb(8, err) * 5 / 16 * 1e6 / (1e6 + 1), 1e-9, 'V(OUT) at the DC point (code 8: d3 high)');
});

/** Every label of `doc` within `tol` of WASM at `n` instants up to `stop`, the readouts of `ids` at the end. */
function sameAsWasm(doc, stop, n, tol, ids, what) {
  const names = [...new Set(doc.labels.map(l => l.name))].filter(x => x !== '0');
  const times = Array.from({ length: n }, (_, k) => (k + 0.5) * stop / n);
  const r = traces(doc, stop, names, times);
  r.forEach((row, i) => row.forEach(([a, b], k) => near(a, b, tol, `${what}: V(${names[k]}) at ${times[i].toExponential(3)}`)));
  // r.at(t, name): WASM's V(name) at the instant nearest t
  r.at = (t, name) => r[Math.min(n - 1, Math.max(0, Math.round(t / stop * n - 0.5)))][names.indexOf(name)][1];
  const { W, J } = both(doc, stop);
  assert.equal(J.load.filter(d => d.severity === 'error' || d.code === 'E_MODEL').length, 0, JSON.stringify(J.load));
  for (const id of ids) {
    assert.deepEqual(Object.keys(J.extra[id] ?? {}).sort(), Object.keys(W.extra[id] ?? {}).sort(), `${what}: readouts of ${id}`);
    for (const [k, v] of Object.entries(W.extra[id] ?? {})) near(J.extra[id][k], v, Math.max(1e-12, 1e-9 * Math.abs(v)), `${what}: ${id}.${k}`);
  }
  return { W, J, r };
}

test('mcu without a program: the GPIO block (models_b.rs Gpio) with out, pwm, pull-up input and open drain, brown-out and back, as WASM', { skip: noWasm }, () => {
  // VDD ramps up, dips below vbor (1.8 V) at 2 ms (outputs released, run 0) and comes back
  const vdd = ['V1', 'vpwl', ['VDD', '0'], { points: [[0, 0], [0.5e-3, 3.3], [2e-3, 3.3], [2.1e-3, 1.5], [2.6e-3, 1.5], [2.7e-3, 3.3]] }];
  const doc = circuit('gpio', [vdd, ['U1', 'mcu', ['VDD', '0', 'PA0', 'PA1', 'PB0', 'PB1'], { gpio: { PA0: 'out1', PA1: 'pwm:2000:0.25', PB0: 'in_pu', PB1: 'od0' } }],
    ['R1', 'res', ['PA0', '0'], { r: 1000 }], ['R2', 'res', ['PA1', '0'], { r: 1000 }], ['R3', 'res', ['PB1', 'VDD'], { r: 10e3 }], ['C1', 'cap', ['PB0', '0'], { c: 1e-9 }]], { dt: 2e-6 });
  const { J, r } = sameAsWasm(doc, 4e-3, 400, 1e-6, ['U1'], 'gpio');
  assert.equal(J.extra.U1.run, 1);
  assert.equal(J.extra.U1.PA1_duty, 0.25);
  near(J.v.PA0, 3.3 * 1000 / 1025, 1e-3, 'PA0 out1 through rout 25 ohm into 1 k');
  // the dip: PA0 released while VDD is below vbor
  assert.ok(r.at(2.4e-3, 'PA0') < 0.8, 'PA0 low during the brown-out');
});

test('mcu without a program: a reset pin (NRST, 40 k pull-up) holds the outputs released, the gpio text form, as WASM', { skip: noWasm }, () => {
  const doc = circuit('gpio-rst', [supply, ['U1', 'mcu', ['VDD', '0', 'NRST', 'PA0', 'PA1'], { pinout: 'VDD GND NRST PA0 PA1', gpio: 'PA0=out1 PA1:pwm:5000:0.5' }],
    ['VR', 'vpulse', ['RIN', '0'], { v1: 3.3, v2: 0, delay: 1e-3, rise: 1e-6, fall: 1e-6, width: 0.5e-3, period: 1 }], ['RR', 'res', ['RIN', 'NRST'], { r: 1000 }],
    ['R1', 'res', ['PA0', '0'], { r: 1000 }], ['R2', 'res', ['PA1', '0'], { r: 2000 }]], { dt: 2e-6 });
  const { r } = sameAsWasm(doc, 2.5e-3, 250, 1e-6, ['U1'], 'reset');
  assert.ok(r.at(1.2e-3, 'PA0') < 0.1, 'PA0 released in reset');
  assert.ok(r.at(0.5e-3, 'PA0') > 3, 'PA0 high before');
});

test('mcu with a Rhai program on a pinmap (mcu.rs Mcu): the ctrl block drives the mapped pins, the GPIO block the rest, as WASM', { skip: noWasm }, () => {
  const code = 'fn step(s, t, ain) {\n  pwm(0, 1000.0, ain[0] / 3.3);\n  dout(1, ain[0] > 1.5);\n}\n';
  const doc = circuit('rhai-pinmap', [supply, ['U1', 'mcu', ['VDD', '0', 'PA0', 'PA1', 'PB0', 'PB1'], { code, pinmap: { PA0: 'ain0', PB0: 'out0', PB1: 'out1' }, gpio: { PA1: 'out1' } }],
    ['VP', 'vpwl', ['PA0', '0'], { points: [[0, 0], [4e-3, 3.3]] }], ['R1', 'res', ['PB0', '0'], { r: 1000 }], ['R2', 'res', ['PB1', '0'], { r: 1000 }], ['R3', 'res', ['PA1', '0'], { r: 1000 }]], { dt: 2e-6 });
  const { J, W } = sameAsWasm(doc, 4e-3, 400, 1e-6, ['U1'], 'rhai');
  near(J.v.PB1, W.v.PB1, 1e-9, 'PB1');
  assert.ok(J.v.PB1 > 3, 'dout(1) high above 1.5 V');
  near(J.v.PA1, 3.3 * 1000 / 1025, 1e-3, 'PA1 out1 from the GPIO block');
});

test('mcu without a program: a bad gpio or pinmap is refused with the message of WASM', { skip: noWasm }, () => {
  const code = 'fn step(s, t, ain) { dout(0, true); }';
  for (const [p, want] of [[{ gpio: { PC7: 'out1' } }, /gpio names pin PC7/], [{ gpio: { VDD: 'out1' } }, /supply pin VDD/], [{ gpio: 'PA0=blink' }, /gpio mode "blink" for PA0/],
    [{ gpio: { PA0: 'pwm:-5:0.5' } }, /gpio mode "pwm:-5:0.5"/], [{ code, pinmap: { PA0: 'x1' } }, /pinmap entry PA0 = "x1" is not ainN or outN/], [{ code, pinmap: { PA0: 'out200' } }, /must be below 159/],
    [{ code, pinmap: { PZ9: 'out0' } }, /pinmap names pin PZ9/]]) {
    const doc = circuit('bad', [supply, ['U1', 'mcu', ['VDD', '0', 'PA0', 'PA1', 'PB0', 'PB1'], p]]);
    let wmsg = '';
    try { const e = new wasm.Engine(JSON.stringify(doc)); e.free(); } catch (err) { wmsg = JSON.stringify(err?.diags ?? []) + String(err?.message ?? err); }
    const j = new JsEngine();
    const d = j.load(structuredClone(doc)).filter(x => x.severity === 'error');
    assert.ok(d.length && want.test(d[0].message), `JS: ${JSON.stringify(d)}`);
    assert.ok(wmsg.includes(d[0].message.replace(/"/g, '\\"')) || wmsg.includes(d[0].message), `${d[0].message}\n  WASM: ${wmsg.slice(0, 400)}`);
  }
});

test('mcu Rhai pinmap with the ctrl peripherals (ctrl.rs): timer_pwm with complement and dead time, pwm_off from on_comp, timer_every, adc_config at its own rate, on_edge, dac, log', { skip: noWasm }, () => {
  const code = [
    'fn init(s) { s.n = 0; s.e = 0; s.a = 0.0; timer_every(0.0005, "tick"); adc_config(1, #{ bits: 8, fs: 20000.0 }); comp_config(0, #{ ain: 0, threshold: 1.65, hyst: 0.1 }); }',
    'fn tick(s, t) { s.n += 1; dout(2, s.n % 2 == 1); }',
    'fn on_adc(s, ch, v) { s.a = v; }',
    'fn on_comp(s, ch, high) { if high { pwm_off(0); } log("comp " + high); }',
    'fn on_edge(s, pin, rising) { s.e += 1; if pin == 1 { log("edge " + rising); } }',
    'fn step(s, t, ain) { timer_pwm(0, 20000.0, 0.4, #{ complementary: 1, deadtime: 2e-7 }); dac(3, s.a); }',
  ].join('\n');
  const pinout = 'VDD GND PA0 PA1 PB0 PB1 PC0 PC1';
  const doc = circuit('rhai-periph', [supply, ['U1', 'mcu', ['VDD', '0', 'PA0', 'PA1', 'PB0', 'PB1', 'PC0', 'PC1'], { code, pinout, pinmap: { PA0: 'ain0', PA1: 'ain1', PB0: 'out0', PB1: 'out1', PC0: 'out2', PC1: 'out3' } }],
    ['VS', 'vsin', ['PA0', '0'], { offset: 1.65, amp: 1.2, freq: 700 }], ['VP', 'vpwl', ['PA1', '0'], { points: [[0, 0], [3e-3, 3.3]] }],
    ['R1', 'res', ['PB0', '0'], { r: 1000 }], ['R2', 'res', ['PB1', '0'], { r: 1000 }], ['R3', 'res', ['PC0', '0'], { r: 1000 }], ['R4', 'res', ['PC1', '0'], { r: 10e3 }]], { dt: 1e-6 });
  sameAsWasm(doc, 3e-3, 600, 1e-6, ['U1'], 'rhai peripherals');
  const { W, J } = both(doc, 3e-3);
  assert.ok(W.logs.some(l => l.startsWith('comp')) && W.logs.some(l => l.startsWith('edge')), W.logs.join('|'));
  assert.deepEqual(J.logs, W.logs);
});

// ------------------------------------------------------------------ the MCU debugger and the logic-analyzer channels

/** The WASM engine and the JS engine of one document behind the calls the live core makes (core.ts, mcuDebugCore.ts): the
 *  WASM pkg's own debug takes the command as JSON text, as wasm.ts WasmEngine passes it. */
function pair(doc) {
  const dt = doc.sim.dt;
  const w = new wasm.Engine(JSON.stringify(doc));
  w.setDt(dt);
  const j = new JsEngine();
  const ld = j.load(structuredClone(doc));
  assert.equal(ld.filter(d => d.severity === 'error' || d.code === 'E_MODEL').length, 0, JSON.stringify(ld));
  j.setDt(dt);
  const W = { name: 'WASM', dt, t: () => w.frame().t, advance: s => w.advance(s, 1e9), debug: (p, c) => w.debug(p, JSON.stringify(c)), debugHalted: () => w.debugHalted(), hasDebug: () => true,
    digitalChannels: () => [...w.digitalChannels()].map(c => ({ name: c.name, width: c.width, part: c.part })), takeDigital: () => w.takeDigital(), runnable: () => true, free: () => w.free(),
    extra: id => { const ex = w.frame().extra, k = [...w.partIds()].indexOf(id); const x = Array.isArray(ex) ? ex[k] : ex?.[id]; return x ? { ...x } : null; } };
  // the JS engine takes whole live steps (core.ts carries the remainder): at least one per call
  const J = { name: 'JS', dt, t: () => j.frame().t, advance: s => j.advance(Math.max(s, dt), 1e9), debug: (p, c) => j.debug(p, c), debugHalted: () => j.debugHalted(), hasDebug: () => j.hasDebug(),
    digitalChannels: () => j.digitalChannels(), takeDigital: () => j.takeDigital(), runnable: () => j.runnable(), free: () => {},
    extra: id => { const x = j.frame().extra?.[id]; return x ? { ...x } : null; } };
  return [W, J];
}
/** mcu_debug.rs run_to_halt: advance until the debugger halts or `max` seconds pass; the halted part id or null */
function runToHalt(l, max) {
  const end = l.t() + max;
  while (l.t() < end - 1e-12) {
    const r = l.advance(end - l.t());
    assert.ok(!r.stopped && !r.halted, `${l.name}: ${JSON.stringify(r.diags)}`);
    const h = l.debugHalted();
    if (h) return h;
  }
  return null;
}
const blinkWith = code => { const d = example('digital-control/mcu-blink.bsc'); d.parts.find(p => p.id === 'U1').p.code = code; d.sim.dt = 1e-4; return d; };
const BLINK = 'pin LED out\nn = 0\nloop\n  n = n + 1\n  LED toggle\n  wait 10ms\nend\n';
const vr = (st, n) => st.vars.find(v => v[0] === n)[1];
const pn = (st, n) => st.pins.find(p => p.name === n);
/** the two engines' debugger states are the same (times and volts within their step's round-off) */
function sameState(a, b, what) {
  const strip = s => JSON.parse(JSON.stringify(s, (k, v) => (k === 'volts' || k === 'vdd' || k === 't' || k === 'until' ? undefined : v)));
  assert.deepEqual(strip(b), strip(a), `${what}: JS state as WASM's`);
  near(b.t, a.t, 1e-9, `${what}: t`);
  near(b.vdd, a.vdd, 1e-6, `${what}: vdd`);
  a.pins.forEach((p, k) => near(b.pins[k].volts, p.volts, 1e-6, `${what}: ${p.name} volts`));
}

test('MCU debugger (mcu_debug.rs): a breakpoint stops before its line, the variables and pins there, Continue runs the rest of the instant; JS as WASM', { skip: noWasm }, () => {
  const states = [];
  for (const l of pair(blinkWith(BLINK))) {
    let st = l.debug('U1', { op: 'bp', lines: [5] });
    assert.equal(st.armed, true); assert.equal(st.halted, false);
    assert.deepEqual(st.lines, [2, 4, 5, 6], `${l.name}: the lines that hold statements`);
    assert.equal(runToHalt(l, 0.1), 'U1');
    st = l.debug('U1', { op: 'state' });
    assert.equal(st.halted, true); assert.equal(st.line, 5); assert.equal(st.thread, 'main'); assert.equal(st.why, 'breakpoint');
    assert.equal(vr(st, 'n'), 1, 'line 4 ran, line 5 did not');
    assert.equal(pn(st, 'LED').value, 0, 'the LED is not toggled yet');
    const t1 = st.t;
    assert.ok(t1 < 1e-3, `${l.name}: the first pass is at the start: ${t1}`);
    assert.ok(Math.abs(l.t() - t1) < 1e-12, `${l.name}: the live view stopped at the stop`);
    states.push(st);
    const r = l.advance(1e-3);
    assert.equal(r.steps, 0, `${l.name}: a halted program holds the circuit`);
    st = l.debug('U1', { op: 'cont' });
    assert.equal(st.halted, false);
    assert.equal(pn(st, 'LED').value, 1, 'Continue ran the rest of the instant: the LED toggled');
    assert.equal(runToHalt(l, 0.1), 'U1');
    st = l.debug('U1', { op: 'state' });
    assert.ok(Math.abs(st.t - t1 - 10e-3) < 1e-6, `${l.name}: the next pass 10 ms later: ${st.t - t1}`);
    assert.equal(vr(st, 'n'), 2);
    states.push(st);
    l.free();
  }
  sameState(states[0], states[2], 'first stop'); sameState(states[1], states[3], 'second stop');
});

test('MCU debugger: Step runs to the next statement, across a wait by advancing the circuit; Continue with nothing armed turns it off; JS as WASM', { skip: noWasm }, () => {
  const seen = [];
  for (const l of pair(blinkWith(BLINK))) {
    l.debug('U1', { op: 'bp', lines: [4] });
    assert.ok(runToHalt(l, 0.1));
    const t0 = l.debug('U1', { op: 'state' }).t;
    l.debug('U1', { op: 'bp', lines: [] });
    let st = l.debug('U1', { op: 'step' });
    assert.deepEqual([st.halted, st.line, st.why, vr(st, 'n')], [true, 5, 'step', 1], l.name);
    st = l.debug('U1', { op: 'step' });
    assert.equal(st.line, 6); assert.equal(pn(st, 'LED').value, 1);
    st = l.debug('U1', { op: 'step' });
    assert.equal(st.halted, false); assert.equal(st.armed, true, 'the step is still to be done');
    assert.equal(st.threads[0].state, 'in wait');
    assert.equal(runToHalt(l, 0.1), 'U1');
    st = l.debug('U1', { op: 'state' });
    assert.equal(st.line, 4, 'after the wait and the loop end, line 4 again');
    assert.ok(Math.abs(st.t - t0 - 10e-3) < 1e-6);
    seen.push(st);
    st = l.debug('U1', { op: 'cont' });
    assert.equal(st.armed, false);
    assert.equal(runToHalt(l, 0.05), null);
    l.free();
  }
  sameState(seen[0], seen[1], 'after the step across the wait');
});

test('MCU debugger: Pause stops at the next statement; the stops leave the waveform as it was (12 stops in 55 ms); JS as WASM', { skip: noWasm }, () => {
  const pause = [];
  for (const l of pair(blinkWith(BLINK))) {
    l.advance(25e-3);
    let st = l.debug('U1', { op: 'pause' });
    assert.equal(st.halted, false);
    assert.equal(runToHalt(l, 0.1), 'U1');
    st = l.debug('U1', { op: 'state' });
    assert.equal(st.line, 4, `${l.name}: the program wakes from its wait at 30 ms`);
    assert.ok(Math.abs(st.t - 30e-3) < 1e-4); assert.equal(st.why, 'pause'); assert.equal(vr(st, 'n'), 3);
    pause.push(st);
    l.free();
  }
  sameState(pause[0], pause[1], 'pause');
  const ends = [];
  const p1 = pair(blinkWith(BLINK)), p2 = pair(blinkWith(BLINK));
  for (const [a, b] of [[p1[0], p2[0]], [p1[1], p2[1]]]) {
    b.debug('U1', { op: 'bp', lines: [5, 6] });
    let stops = 0;
    while (b.t() < 0.055) {
      if (runToHalt(b, 0.055 - b.t())) { stops++; while (b.debug('U1', { op: 'cont' }).halted === true) stops++; }
    }
    assert.equal(stops, 12, `${b.name}: two stops in each of the 6 passes`);
    while (a.t() < b.t() - 1e-12) a.advance(b.t() - a.t());
    const sa = a.debug('U1', { op: 'state' }), sb = b.debug('U1', { op: 'state' });
    assert.equal(sa.armed, false, 'reading the state does not arm the debugger');
    assert.equal(vr(sa, 'n'), vr(sb, 'n'));
    near(pn(sb, 'LED').volts, pn(sa, 'LED').volts, 1e-3, `${b.name}: the LED pin with and without the stops`);
    ends.push(sb); a.free(); b.free();
  }
  sameState(ends[0], ends[1], 'after 12 stops');
});

test('MCU debugger: Arduino-style lines, two MCUs with their own breakpoints, and a part without a program refused with the WASM text', { skip: noWasm }, () => {
  const code = 'int n = 0;\nvoid setup() {\n  pinMode(LED, OUTPUT);\n}\nvoid loop() {\n  n = n + 1;\n  digitalWrite(LED, HIGH);\n  delay(10);\n}\n';
  for (const l of pair(blinkWith(code))) {
    l.debug('U1', { op: 'bp', lines: [7] });
    assert.ok(runToHalt(l, 0.1));
    let st = l.debug('U1', { op: 'state' });
    assert.equal(st.line, 7); assert.equal(vr(st, 'n'), 1);
    st = l.debug('U1', { op: 'step' });
    assert.equal(st.line, 8);
    const msg = (p) => { try { l.debug(p, { op: 'state' }); return ''; } catch (e) { return e?.diags?.[0]?.message ?? String(e); } };
    assert.equal(msg('R1'), 'R1 has no program to debug.', l.name);
    assert.equal(msg('NOPE'), 'There is no part NOPE.', l.name);
    l.free();
  }
  const two = [];
  for (const l of pair(example('digital-control/mcu-uart-two-mcus.bsc'))) {
    assert.equal(l.debug('U2', { op: 'bp', lines: [8] }).armed, true);
    assert.equal(l.debug('U1', { op: 'state' }).armed, false);
    assert.equal(runToHalt(l, 0.05), 'U2');
    const s2 = l.debug('U2', { op: 'state' });
    assert.equal(s2.thread, 'when U gets'); assert.equal(s2.line, 8);
    assert.ok(s2.buses[0].bytes[0] >= 126 && s2.buses[0].bytes[0] <= 128, JSON.stringify(s2.buses));
    assert.equal(l.debug('U1', { op: 'state' }).halted, false);
    l.debug('U2', { op: 'cont' });
    assert.equal(runToHalt(l, 0.05), 'U2');
    const t2 = l.debug('U2', { op: 'state' }).t;
    assert.ok(Math.abs(t2 - s2.t - 20e-3) < 2e-3);
    l.debug('U2', { op: 'cont' });
    l.debug('U1', { op: 'bp', lines: [6] });
    assert.equal(runToHalt(l, 0.05), 'U1');
    l.debug('U1', { op: 'cont' });
    assert.equal(runToHalt(l, 0.05), 'U2');
    two.push(l.debug('U2', { op: 'state' }));
    l.free();
  }
  sameState(two[0], two[1], 'two MCUs');
});

test('MCU debugger through the live core (mcuDebugCore.ts as core.ts drives it): breakpoints from the document, the halt notice, Step, Continue; the same messages from both engines', { skip: noWasm }, () => {
  const doc = blinkWith(BLINK);
  doc.parts.find(p => p.id === 'U1').breakpoints = [5];
  const logs = [];
  for (const l of pair(doc)) {
    const core = new McuDebugCore(), msgs = [];
    msgs.push(...core.apply(l, doc));
    assert.ok(core.armed.has('U1'), `${l.name}: the document's breakpoints armed U1`);
    // core.ts loop: no advance while a program holds the circuit, a poll after every chunk while one is armed
    const tick = () => { if (core.halted) { if (!core.resume(l, m => msgs.push(m))) return; } l.advance(1e-3); if (core.armed.size) { const m = core.poll(l); if (m) msgs.push(m); } };
    for (let k = 0; k < 40 && !core.halted; k++) tick();
    assert.equal(core.halted, 'U1');
    msgs.push(...core.command(l, 'U1', { op: 'step' }, 1));
    msgs.push(...core.command(l, 'U1', { op: 'cont' }, 2));
    for (let k = 0; k < 40 && !core.halted; k++) tick();
    msgs.push(...core.command(l, 'U1', { op: 'off' }, 3));
    for (let k = 0; k < 15; k++) tick();
    assert.equal(core.halted, null); assert.equal(core.armed.size, 0);
    msgs.push(...core.command(l, 'R1', { op: 'state' }, 4));
    logs.push(msgs.map(m => ({ id: m.id, part: m.part, halt: !!m.halt, note: m.note ?? null, error: m.error ?? null, line: m.state?.line ?? null, halted: m.state?.halted ?? null, why: m.state?.why ?? null, n: m.state ? vr(m.state, 'n') : null })));
    l.free();
  }
  assert.ok(logs[0].some(m => m.halt && m.line === 5), JSON.stringify(logs[0]));
  assert.ok(logs[0].some(m => m.id === 1 && m.line === 6 && m.why === 'step'), JSON.stringify(logs[0]));
  assert.ok(logs[0].some(m => m.id === 4 && m.note === 'error' && m.error === 'R1 has no program to debug.'), JSON.stringify(logs[0]));
  assert.deepEqual(logs[1], logs[0]);
});

/** Both engines' channels and every channel's edges to `stop`: the same list, the same values in the same order, each
 *  edge within `tolT` of WASM's. */
function sameDigital(doc, stop, tolT, what) {
  const runs = [];
  for (const l of pair(doc)) {
    const ch = l.digitalChannels(), ev = ch.map(() => []);
    const drain = () => { const r = l.takeDigital(); for (let k = 0; k < r.t.length; k++) ev[r.ch[k]].push([r.t[k], r.value[k]]); };
    drain();
    while (l.t() < stop - 1e-12) { const r = l.advance(Math.min(stop / 40, stop - l.t())); assert.ok(!r.stopped && !r.halted, `${l.name}: ${JSON.stringify(r.diags)}`); drain(); }
    runs.push({ ch, ev });
    l.free();
  }
  const [W, J] = runs;
  assert.deepEqual(J.ch, W.ch, `${what}: the channels`);
  assert.ok(W.ch.length > 0, `${what}: no channels`);
  let edges = 0;
  W.ch.forEach((c, k) => {
    const a = W.ev[k], b = J.ev[k];
    assert.deepEqual(b.map(e => e[1]), a.map(e => e[1]), `${what}: ${c.name} values`);
    a.forEach((e, i) => { near(b[i][0], e[0], tolT, `${what}: ${c.name} edge ${i}`); edges++; });
  });
  return edges;
}

test('logic-analyzer channels (Device::digital): mcu pins, ctrl outputs and ADC codes, fsm state, dac code, ws2812 colour, gates, flip-flops, 555, the GPIO block; the same channels and edges as WASM', { skip: noWasm }, () => {
  let n = 0;
  n += sameDigital(blinkWith(BLINK), 0.06, 1e-9, 'mcu blink');
  n += sameDigital(example('digital-control/mcu-uart-two-mcus.bsc'), 0.03, 1e-9, 'two MCUs over UART');
  n += sameDigital(example('state-machines/pedestrian-crossing-controller.bsc'), 0.02, 1e-9, 'fsm');
  n += sameDigital(example('data-converters/sar-adc-4bit-ctrl.bsc'), 4e-3, 1e-9, 'ctrl SAR');
  n += sameDigital(example('displays/ws2812-chain-ctrl.bsc'), 1.4e-4, 1e-9, 'ws2812');
  n += sameDigital(example('data-converters/dac-sine-generator-lut.bsc'), 2e-3, 1e-9, 'dac');
  n += sameDigital(example('digital-and-mixed/xor-edge-detector.bsc'), 2e-4, 1e-9, 'gates');
  n += sameDigital(example('timing/555-pwm-dimmer.bsc'), 2e-3, 1e-9, '555');
  n += sameDigital(example('combinational-logic/binary-to-gray.bsc'), 2e-3, 1e-9, 'counter4 and gate');
  const gpio = circuit('gpio', [supply, ['U1', 'mcu', ['VDD', '0', 'PA0', 'PA1', 'PB0', 'PB1'], { gpio: { PA0: 'out1', PA1: 'pwm:2000:0.25', PB0: 'in_pu', PB1: 'od0' } }], ['R1', 'res', ['PA1', '0'], { r: 1000 }]], { dt: 2e-6 });
  n += sameDigital(gpio, 2e-3, 1e-9, 'GPIO block');
  assert.ok(n > 100, `edges compared: ${n}`);
});

// ------------------------------------------------------------------ displays (models_b_display.rs)
/** The readouts of part `id` in both engines at each of `times` (the live engines run to each instant in turn). */
function readoutsAt(doc, id, times) {
  const out = [];
  for (const l of pair(doc)) {
    const rows = [];
    for (const t of times) {
      while (l.t() < t - 1e-12) { const r = l.advance(t - l.t()); assert.ok(!r.stopped && !r.halted, `${l.name}: ${JSON.stringify(r.diags)}`); }
      rows.push({ t: l.t(), ...extraOf(l, id) });
    }
    out.push(rows);
    l.free();
  }
  return out;
}
/** the frame extras of a part in the pair's engine (WASM: by part index, JS: by id) */
function extraOf(l, id) { return l.extra(id) ?? {}; }
/** every readout of both runs equal at every instant (numbers within 1e-12 relative, idd within 1e-9) */
function sameReadouts(rows, what) {
  const [W, J] = rows;
  W.forEach((w, i) => {
    const j = J[i];
    assert.deepEqual(Object.keys(j).sort(), Object.keys(w).sort(), `${what}: readouts at ${w.t}`);
    for (const k of Object.keys(w)) { if (k === 't') continue; near(j[k], w[k], k === 'idd' ? 1e-9 : 1e-12 * Math.max(1, Math.abs(w[k])), `${what}: ${k} at ${w.t.toExponential(4)}`); }
  });
}
const nibbles = (rs, b) => [b >> 4, b & 15].flatMap(n => nib(rs, n));
const nib = (rs, n) => [`RS ${rs ? 'on' : 'off'}`, ...[0, 1, 2, 3].map(k => `D${4 + k} ${(n >> k) & 1 ? 'on' : 'off'}`), 'E on', 'wait 1us', 'E off', 'wait 1us'];

test('display hd44780 (4-bit bus, RW grounded): function set, display on, entry mode, clear, DDRAM writes on two lines; the characters, cursor, busy flag and contrast as WASM at every instant, and a write while busy warned as WASM', { skip: noWasm }, () => {
  const lines = ['pin RS out', 'pin E out', 'pin D4 out', 'pin D5 out', 'pin D6 out', 'pin D7 out', 'wait 20ms',
    ...nib(false, 0x2), 'wait 50us', ...nibbles(false, 0x28), 'wait 50us', ...nibbles(false, 0x0f), 'wait 50us', ...nibbles(false, 0x06), 'wait 50us',
    ...nibbles(false, 0x01), 'wait 2ms', ...nibbles(true, 0x48), 'wait 50us', ...nibbles(true, 0x69), 'wait 50us', ...nibbles(false, 0xc0), 'wait 50us', ...nibbles(true, 0x21), 'wait 50us', 'print "done"'];
  const parts = code => circuit('lcd', [['V1', 'vdc', ['VDD', '0'], { v: 5 }], mcu('U1', ['RS', 'E', 'D4', 'D5', 'D6', 'D7'], code),
    ['U2', 'display', ['0', 'VDD', '0', 'RS', '0', 'E', '', '', '', '', 'D4', 'D5', 'D6', 'D7', 'BLA', '0'], {}, 'hd44780'], ['RB', 'res', ['VDD', 'BLA'], { r: 100 }]], { dt: 1e-6 });
  const doc = parts(lines.join('\n') + '\n');
  const end = 24.5e-3, times = Array.from({ length: 49 }, (_, k) => 20e-3 + (k + 0.5) * (end - 20e-3) / 49);
  const rows = readoutsAt(doc, 'U2', times);
  sameReadouts(rows, 'hd44780');
  const last = rows[1][rows[1].length - 1];
  assert.deepEqual([last.c0, last.c1, last.c2, last.c16, last.c17], [72, 105, 32, 33, 32], JSON.stringify(last));
  assert.equal(last.cursor, 17); assert.equal(last.on, 1); assert.equal(last.contrast, 1);
  assert.ok(last.backlight > 0.5 && last.backlight <= 1, `backlight ${last.backlight}`);
  assert.ok(rows[1].some(r => r.busy === 1), 'the clear holds the busy flag for 1.52 ms');
  // a write right after the clear is lost and warned
  const fast = lines.slice(); fast.splice(fast.indexOf('wait 2ms'), 1, 'wait 100us');
  const { W, J } = both(parts(fast.join('\n') + '\n'), 23e-3);
  const tw = ds => ds.filter(d => d.code === 'W_TIMING').map(d => d.message);
  assert.deepEqual(tw(J.diags), tw(W.diags));
  assert.equal(tw(J.diags).length, 1, JSON.stringify(J.diags));
  assert.equal(J.extra.U2.c0, W.extra.U2.c0);
});

test('display oled_spi (SSD1306 over 4-wire SPI, RES): charge pump, display on, horizontal addressing, 4 data bytes; the panel and its supply as WASM, the GDDRAM in closed form', { skip: noWasm }, () => {
  const code = 'bus S spi SCK MOSI MISO CS 2MHz\npin DC out\npin RES out\nRES off\nwait 10us\nRES on\nwait 10us\nDC off\nsend S 0x8D 0x14 0xAF 0x20 0x00 0x81 0xC0\nDC on\nsend S 0xFF 0x0F 0xF0 0x01\nwait 20us\nprint "done"\n';
  const doc = circuit('oled-spi', [supply, mcu('U1', ['SCK', 'MOSI', 'MISO', 'CS', 'DC', 'RES'], code), ['U2', 'display', ['0', 'VDD', 'SCK', 'MOSI', 'RES', 'DC', 'CS'], {}, 'oled_spi'], ['RM', 'res', ['MISO', '0'], { r: 10e3 }]], { dt: 1e-7 });
  const times = Array.from({ length: 40 }, (_, k) => (k + 0.5) * 1e-6 * 2);
  const rows = readoutsAt(doc, 'U2', [...times, 120e-6]);
  sameReadouts(rows, 'oled_spi');
  const last = rows[1][rows[1].length - 1];
  assert.deepEqual([last.on, last.bytes, last.contrast], [1, 4, 0xc0 / 255]);
  near(last.lit, (8 + 4 + 4 + 1) / 8192, 1e-15, 'lit = the set bits of the GDDRAM');
  const j = new JsEngine(); j.load(structuredClone(doc)); j.setDt(1e-7);
  while (j.frame().t < 120e-6) j.advance(10e-6, 1e9);
  const fb = j['devOfPart'][doc.parts.findIndex(p => p.id === 'U2')].framebuffer();
  assert.deepEqual([...fb.slice(0, 5)], [0xff, 0x0f, 0xf0, 0x01, 0], 'page 0, columns 0..3');
});

test('display tft_spi (ILI9341): sleep out, display on, CASET / PASET to a 2 x 2 window, RAMWR of four RGB565 pixels, the LED backlight behind 10 ohm; the mean colours, pixel count and backlight as WASM, the frame buffer in closed form', { skip: noWasm }, () => {
  const code = ['bus S spi SCK MOSI MISO CS 4MHz', 'pin DC out', 'pin RST out', 'RST on', 'wait 5us', 'DC off', 'send S 0x11', 'wait 10us', 'send S 0x29', 'send S 0x2A', 'DC on', 'send S 0 0 0 1', 'DC off', 'send S 0x2B', 'DC on', 'send S 0 0 0 1',
    'DC off', 'send S 0x2C', 'DC on', 'send S 0xF8 0x00 0x07 0xE0 0x00 0x1F 0xFF 0xFF', 'wait 10us', 'print "done"'].join('\n') + '\n';
  const doc = circuit('tft', [supply, mcu('U1', ['SCK', 'MOSI', 'MISO', 'CS', 'DC', 'RST'], code), ['U2', 'display', ['VDD', '0', 'CS', 'RST', 'DC', 'MOSI', 'SCK', 'VDD', 'MISO'], {}, 'tft_spi'], ['RM', 'res', ['MISO', '0'], { r: 10e3 }]], { dt: 1e-7 });
  const times = Array.from({ length: 30 }, (_, k) => (k + 0.5) * 4e-6);
  const rows = readoutsAt(doc, 'U2', [...times, 150e-6]);
  sameReadouts(rows, 'tft_spi');
  const last = rows[1][rows[1].length - 1];
  assert.equal(last.on, 1); assert.equal(last.pixels, 4);
  near(last.r, 62 / (31 * 76800), 1e-15, 'mean red'); near(last.g, 126 / (63 * 76800), 1e-15, 'mean green'); near(last.b, 62 / (31 * 76800), 1e-15, 'mean blue');
  assert.ok(last.backlight > 0, `backlight ${last.backlight}`);
  const j = new JsEngine(); j.load(structuredClone(doc)); j.setDt(1e-7);
  while (j.frame().t < 150e-6) j.advance(10e-6, 1e9);
  const fb = j['devOfPart'][doc.parts.findIndex(p => p.id === 'U2')].framebuffer();
  assert.deepEqual([fb[0], fb[1], fb[240], fb[241], fb[2]], [0xf800, 0x07e0, 0x001f, 0xffff, 0], 'the 2 x 2 window at (0, 0)');
});

test('display epaper (SSD1680): hardware reset and software reset hold BUSY for 2 ms and 10 ms, RAM write, refresh for t_refresh, deep sleep; BUSY edges, black fraction and refreshes as WASM, the MCU reading BUSY', { skip: noWasm }, () => {
  const code = ['bus S spi SCK MOSI MISO CS 4MHz', 'pin DC out', 'pin RST out', 'pin BUSY in', 'RST off', 'wait 100us', 'RST on', 'wait 3ms', 'DC off', 'send S 0x12', 'wait 1ms', 'print "busy" BUSY', 'wait 10ms', 'print "busy" BUSY',
    'send S 0x24', 'DC on', 'send S 0x00 0x0F', 'DC off', 'send S 0x20', 'wait 1ms', 'print "busy" BUSY', 'wait 3ms', 'print "busy" BUSY', 'send S 0x10', 'DC on', 'send S 0x01', 'wait 50us', 'print "done"'].join('\n') + '\n';
  const doc = circuit('epd', [supply, mcu('U1', ['SCK', 'MOSI', 'MISO', 'CS', 'DC', 'RST', 'BUSY'], code), ['U2', 'display', ['VDD', '0', 'MOSI', 'SCK', 'CS', 'DC', 'RST', 'BUSY'], { t_refresh: 2e-3 }, 'epaper'], ['RM', 'res', ['MISO', '0'], { r: 10e3 }]], { dt: 1e-6 });
  const edges = sameDigital(doc, 20e-3, 1e-9, 'epaper BUSY');
  assert.ok(edges >= 6, `edges ${edges}`);
  const rows = readoutsAt(doc, 'U2', Array.from({ length: 40 }, (_, k) => (k + 0.5) * 0.5e-3));
  sameReadouts(rows, 'epaper');
  const last = rows[1][rows[1].length - 1];
  near(last.black, 12 / 32000, 1e-15, 'black = the cleared bits of the RAM shown');
  assert.deepEqual([last.refreshes, last.sleep, last.busy], [1, 1, 0]);
  const { W, J } = both(doc, 20e-3);
  assert.deepEqual(J.logs, W.logs);
  assert.deepEqual(J.logs, ['busy 1', 'busy 0', 'busy 1', 'busy 0', 'done']);
});
