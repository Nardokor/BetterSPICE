// The JS fallback's step control at a switching edge and the DC point of a script-driven circuit, after the fixes to
// (1) the operating point's cycle detection (a ctrl part's script state is not a saved numeric state: engine.rs op_from
// puts nothing back for it, so the point is the last solve with its outputs as its DC accept left them) and (2) the
// accept smoothness (a digital chip's output transition is an Edge ramp, continuous in value and slope: engine.rs
// AcceptCtx::smooth keeps the integration order and step history across it instead of restarting as backward Euler).
// The reference numbers are the WASM engine's at this commit (the live suite's reference), measured with
// tools/qa/live on the same example; the WASM half runs too when a package is present.
// Run: node --test ui/tests/js-smooth-step.test.mjs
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
const root = path.join(here, '..', '..');
const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
/** an example, with a vendor subcircuit that has a live equivalent (p.equiv) turned into that part, as the live view runs it */
function example(rel) {
  const d = JSON.parse(fs.readFileSync(path.join(root, 'examples', rel), 'utf8'));
  d.parts = d.parts.map(p => (p.type === 'subckt' && p.p?.equiv?.type ? { ...p, type: p.p.equiv.type, variant: p.p.equiv.variant, pins: p.p.equiv.pins.map(k => p.pins[k]), p: { ...p.p.equiv.p } } : p));
  return d;
}
const key = q => `${q[0]},${q[1]}`;
const net = (f, q) => f.netOfPoint.get(key(q));
/** V(L2) over [0.75 stop, stop] and the run's accepted-step count: the live suite's own signal (the gate output the
 *  matrix's third column drives), one sample per accepted step from the t = 0 frame on. */
function run(rel, dt, stop) {
  const doc = example(rel);
  const js = new JsEngine();
  const ld = js.load(structuredClone(doc));
  assert.deepEqual(ld.filter(d => d.severity === 'error'), [], JSON.stringify(ld));
  js.setDt(dt);
  const at = new Map();
  for (const l of doc.labels || []) if (!at.has(l.name)) at.set(l.name, l.at.join(','));
  const li = net(js.frame(), doc.labels.find(l => l.name === 'L2').at);
  assert.ok(li !== undefined, 'L2 on a net');
  const t = [], v = [];
  const grab = () => { const f = js.frame(); t.push(f.t); v.push(f.nodeV[li]); };
  grab();
  js.onStep = grab;
  const frames = Math.min(200000, Math.ceil(stop / dt)), chunk = stop / frames;
  let acc = 0, steps = 0, stopped = null;
  while (t[t.length - 1] < stop * (1 - 1e-9)) {
    acc += chunk;
    const a = js.advance(acc, 1e6); acc -= a.simTime; steps += a.steps ?? 0;
    if (a.halted) { stopped = (a.diags ?? []).map(d => d.code).join(',') || 'HALTED'; break; }
    if (!a.steps) { stopped = 'NO_PROGRESS'; break; }
  }
  js.onStep = null;
  const a0 = 0.75 * stop; let lo = Infinity, hi = -Infinity;
  for (let k = 0; k < t.length; k++) if (t[k] >= a0 && t[k] <= stop) { lo = Math.min(lo, v[k]); hi = Math.max(hi, v[k]); }
  return { ld, stopped, steps, t, v, pp: hi - lo, last: t[t.length - 1] };
}
/** the x in [lo, hi] where the rising function f is 0 */
const root0 = (f, lo, hi) => { for (let k = 0; k < 200; k++) { const m = (lo + hi) / 2; if (f(m) > 0) hi = m; else lo = m; } return lo; };
test('charlieplexing: the operating point is the program\'s first step, by hand calculation', () => {
  const js = new JsEngine();
  const ld = js.load(example('displays/charlieplexing-3-pins-6-leds.bsc'));
  assert.deepEqual(ld.filter(d => d.severity === 'error'), [], JSON.stringify(ld));
  // the program sets its outputs once at the DC point and they stay: a stable state, no warning
  assert.ok(!ld.some(d => d.code === 'W_DC_CYCLE'), JSON.stringify(ld));
  const f = js.frame();
  // step 0 of the program: hi[0] = 0, lo[0] = 1, so buffer 0 drives high, buffer 1 low and buffer 2 is off (its enable, active low, high)
  for (const [q, v] of [[[23, 19], 3.3], [[23, 21], 0], [[23, 23], 0], [[23, 25], 0], [[23, 27], 0], [[23, 29], 3.3]]) {
    const k = net(f, q);
    assert.ok(k !== undefined, `controller output at ${q} on a net`);
    assert.ok(Math.abs(f.nodeV[k] - v) < 1e-9, `controller output at ${q} = ${f.nodeV[k]} V, want ${v} V`);
  }
  // D01 (red) carries the current from L0 to L1: 3.3 V = I (50 + 330 + 40) + V(red, I). The HC buffer has 50 ohm up and 40 ohm down
  // (common.rs Family::rout), an LED V = n Vt ln(I / Is + 1) + I Rs with 1e-18 / 1.9 / 2 for red, 1e-20 / 2.0 / 2 for green (DEVICES.md)
  const Vt = 1.38064852e-23 / 1.6021766208e-19 * 300.15, led = (i, is, n) => n * Vt * Math.log(i / is + 1) + 2 * i;
  const red = i => led(i, 1e-18, 1.9), green = i => led(i, 1e-20, 2.0);
  const I = root0(i => i * (50 + 330 + 40) + red(i) - 3.3, 0, 0.02), L0 = 3.3 - 50 * I, L1 = 40 * I;
  // L2 floats between D02 (red, from L0) and D21 (green, to L1), each behind 330 ohm
  const J = root0(i => 660 * i + red(i) + green(i) - (L0 - L1), 0, 1e-3), L2 = L0 - 330 * J - red(J);
  assert.ok(Math.abs(I - 3.65e-3) < 1e-5 && Math.abs(L0 - 3.1176) < 1e-4 && Math.abs(L1 - 0.1459) < 1e-4 && Math.abs(L2 - 1.7859) < 1e-4, `${I} A, ${L0}, ${L1}, ${L2} V`);
  const labels = JSON.parse(fs.readFileSync(path.join(root, 'examples', 'displays', 'charlieplexing-3-pins-6-leds.bsc'), 'utf8')).labels;
  for (const [name, v] of [['L0', L0], ['L1', L1], ['L2', L2]]) {
    const k = net(f, labels.find(l => l.name === name).at);
    assert.ok(k !== undefined, `${name} on a net`);
    assert.ok(Math.abs(f.nodeV[k] - v) < 2e-4, `${name} = ${f.nodeV[k]} V at the operating point, want ${v} V`);
  }
});
test('charlieplexing: a digital output edge keeps the integration order and history (the same waveform as WASM)', () => {
  const r = run('displays/charlieplexing-3-pins-6-leds.bsc', 5e-7, 1.2e-3);
  assert.equal(r.stopped, null, `the run stopped: ${r.stopped}`);
  // counted from 1 us on: the start from the wrong operating point had a switching edge at t = 0, 32 steps in the first microsecond
  // instead of 8. After it both starts take the same steps, 2,690 and 2,691
  const steps = r.t.filter(t => t >= 1e-6).length;
  assert.ok(steps > 2670 && steps < 2710, `accepted steps after 1 us ${steps}`);
  // What both engines accept here at this step: V(L2) over the last quarter 1.52675..3.15538 V, peak to peak
  // 1.6286305706862672 V. A restart as backward Euler at each
  // gate edge leaves the falling edge's ring undamped: peak to peak 2.4314794788329 V (the engine before this change).
  const REF = 1.6286305706862672;
  if (!wasm) {
    // no package: the JS engine against the recorded value; with one, the real WASM value is the reference below
    assert.ok(Math.abs(r.pp - REF) < 1e-9, `V(L2) peak to peak ${r.pp} V over the last quarter`);
    return;
  }
  const doc = example('displays/charlieplexing-3-pins-6-leds.bsc');
  const e = new wasm.Engine(JSON.stringify(doc));
  e.setDt(5e-7);
  const names = ['V(L2)'], chans = [];
  const nn = e.netNames();
  chans.push(nn.indexOf('L2'));
  e.setSampler(Int32Array.from(chans), Uint32Array.from([]), 1e-300);
  let buf = new Float64Array(1 << 16), len = 0;
  const f0 = e.frame();
  buf[0] = f0.t; buf[1] = f0.nodeV[chans[0]]; len = 2;
  let t = 0; const w0 = performance.now();
  while (t < 1.2e-3 && performance.now() - w0 < 60000) {
    const a = e.advance(5e-7, 1e9); t = a.t;
    const n = e.sampledLen(); if (len + 2 * n > buf.length) { const nb = new Float64Array(Math.max(buf.length * 2, len + 2 * n)); nb.set(buf.subarray(0, len)); buf = nb; }
    e.takeSamples(buf.subarray(len, len + 2 * n)); len += 2 * n;
    if (a.stopped) break;
  }
  e.free();
  const T = [], V = [];
  for (let k = 0; k < len / 2; k++) { T.push(buf[2 * k]); V.push(buf[2 * k + 1]); }
  let wlo = Infinity, whi = -Infinity;
  for (let k = 0; k < T.length; k++) if (T[k] >= 0.75 * 1.2e-3 && T[k] <= 1.2e-3) { wlo = Math.min(wlo, V[k]); whi = Math.max(whi, V[k]); }
  const wpp = whi - wlo;
  // the reference is the real WASM value on this machine: both engines must give the recorded value, and the JS engine
  // must agree with the WASM one (a package built before the step-control change gives 2.4314794788329 V here)
  assert.ok(Math.abs(wpp - REF) < 1e-9, `WASM V(L2) peak to peak ${wpp} V over the last quarter, expected ${REF} V`);
  assert.ok(Math.abs(r.pp - wpp) < 1e-9, `peak to peak against WASM: JS ${r.pp}, WASM ${wpp}`);
});
test('the lead-acid charger runs to its 60 ms end (no E_NEWTON halt)', () => {
  const doc = example('batteries-and-charging/offline-flyback-variant-bridge-lead-acid-charger.bsc');
  const js = new JsEngine();
  const ld = js.load(structuredClone(doc));
  assert.deepEqual(ld.filter(d => d.severity === 'error'), [], JSON.stringify(ld));
  const dt = 4e-6, stop = 0.06;
  js.setDt(dt);
  const frames = Math.ceil(stop / dt), chunk = stop / frames;
  let acc = 0, t = 0, steps = 0, halted = null;
  const w0 = performance.now();
  while (t < stop && performance.now() - w0 < 60000) {
    acc += chunk;
    const a = js.advance(acc, 1e6); acc -= a.simTime; steps += a.steps ?? 0; t = js.frame().t;
    if (a.halted) { halted = (a.diags ?? []).map(d => d.code).join(',') || 'HALTED'; break; }
  }
  assert.equal(halted, null, `halted at ${t} s: ${halted}`);
  assert.ok(t >= 0.0599, `reached ${t} s`);
  assert.ok(steps > 14000 && steps < 16000, `accepted steps ${steps}`);
});
