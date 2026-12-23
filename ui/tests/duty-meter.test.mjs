// V1 (owner, 28 Nov): the duty and period readouts of the gate-drive models (ctrl.rs / ctrl_pwm.rs / ctrl_uc.rs DutyMeter,
// the JS engine's dutyMeter.ts): gatedrv (OUT, HO, LO), pwmctl and ledctl (GATE), hbridge (OUT1, OUT2), uc384x (OUT). On
// example circuits that switch, the readout is checked against the output waveform itself (the outside reference: the
// high time at the middle level between the waveform's low and high, the crossings interpolated between engine steps,
// as the duty measurement reads it), cycle by cycle, in the WASM engine and in the JS engine, and the two engines'
// readouts against each other. Needs a WASM package with the readouts (BSPICE_LIVE_PKG, else ui/src/engine/wasm/pkg;
// the WASM half is skipped without one).
// Run: node --test ui/tests/duty-meter.test.mjs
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

const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
const root = path.join(here, '..', '..');
/** an example, with a vendor subcircuit that has a live equivalent (p.equiv) turned into that part, as the live view runs it */
function example(rel) {
  const d = JSON.parse(fs.readFileSync(path.join(root, 'examples', rel), 'utf8'));
  d.parts = d.parts.map(p => (p.type === 'subckt' && p.p?.equiv?.type ? { ...p, type: p.p.equiv.type, variant: p.p.equiv.variant, pins: p.p.equiv.pins.map(k => p.pins[k]), p: { ...p.p.equiv.p } } : p));
  return d;
}
const key = (q) => `${q[0]},${q[1]}`;

/** Run `doc` in one engine: settle to `t0`, then frames every `h` to `t1`; per frame the output (pin `pin` of `id`
 *  against pin `ref`) and the readouts `<name>_duty` / `<name>_period`. */
function run(kind, doc, id, pin, ref, name, t0, t1, h) {
  const part = doc.parts.find(p => p.id === id);
  let e, frame, adv, netOf;
  if (kind === 'wasm') {
    e = new wasm.Engine(JSON.stringify(doc));
    const m = e.netOfPoint();
    netOf = q => (m instanceof Map ? m.get(key(q)) : m[key(q)]);
    frame = () => e.frame();
    adv = s => e.advance(s, 1e9);
  } else {
    e = new JsEngine();
    const ld = e.load(structuredClone(doc));
    assert.equal(ld.filter(d => d.severity === 'error').length, 0, JSON.stringify(ld));
    frame = () => e.frame();
    netOf = q => frame().netOfPoint.get(key(q));
    adv = s => e.advance(s, 1e9);
  }
  const no = netOf(part.pins[pin]), nr = netOf(part.pins[ref]);
  assert.ok(no !== undefined && nr !== undefined, `${id} pins on nets`);
  // in steps of at most the circuit's own live step, so the engine's step does not change with the frame spacing
  const dt = doc.sim?.dt ?? 1e-7;
  e.setDt(dt);
  let t = 0;
  // a request the engine cannot advance (time stays put) fails here at once, it never loops (the JS engine on 5 Dec stopped 3.4e-9 s short of 4 ms and answered every later request with no step)
  for (let stuck = 0; t < t0 - 1e-15;) { adv(Math.min(dt * 1000, t0 - t)); const nt = frame().t; stuck = nt > t ? 0 : stuck + 1; assert.ok(stuck < 50, `${kind}: time does not move at ${nt} (asked to reach ${t0})`); t = nt; }
  // then the live step set to the frame spacing (both engines alike), one frame per step
  e.setDt(h);
  const rows = [];
  while (t < t1) {
    adv(h);
    const f = frame();
    assert.ok(f.t > t, `${kind}: time moves (${t})`);
    t = f.t;
    const x = f.extra?.[id] ?? {};
    rows.push({ t, v: f.nodeV[no] - (nr > 0 ? f.nodeV[nr] : 0), d: x[`${name}_duty`], p: x[`${name}_period`] });
  }
  return rows;
}

/** The waveform's cycles: rise and fall crossings of the middle level (linear between frames), [r1, f1, r2] each. */
function cycles(rows) {
  let lo = Infinity, hi = -Infinity;
  for (const r of rows) { lo = Math.min(lo, r.v); hi = Math.max(hi, r.v); }
  const mid = (lo + hi) / 2, ups = [], downs = [];
  for (let k = 1; k < rows.length; k++) {
    const a = rows[k - 1], b = rows[k];
    const tc = a.t + (mid - a.v) / (b.v - a.v) * (b.t - a.t);
    if (a.v < mid && b.v >= mid) ups.push(tc);
    if (a.v >= mid && b.v < mid) downs.push(tc);
  }
  const out = [];
  for (let k = 1; k < ups.length; k++) {
    const f = downs.find(x => x > ups[k - 1] && x < ups[k]);
    if (f !== undefined) out.push([ups[k - 1], f, ups[k]]);
  }
  return { out, swing: hi - lo };
}

/** The readout after each cycle's closing rise (and before the next fall) against that cycle's duty and period. */
function compare(rows, h, label) {
  const { out, swing } = cycles(rows);
  assert.ok(swing > 1, `${label}: the output switches (swing ${swing} V)`);
  assert.ok(out.length >= 3, `${label}: at least 3 full cycles (${out.length})`);
  let n = 0, worst = 0;
  for (let k = 0; k < out.length; k++) {
    const [r1, f1, r2] = out[k], nextFall = out[k + 1]?.[1] ?? Infinity;
    const d = (f1 - r1) / (r2 - r1), per = r2 - r1;
    // each crossing is known to a frame (h) at worst, the transitions' shapes to about 0.1 % of a period
    const tol = 2 * h / per + 1e-3;
    // frames well inside the high time that follows the cycle (the readout takes a cycle at its rise's start)
    for (const r of rows) if (r.t > r2 + 0.1 * (nextFall - r2) && r.t < r2 + 0.9 * Math.min(nextFall - r2, per)) {
      assert.ok(Math.abs(r.d - d) <= tol, `${label} at ${r.t}: readout duty ${r.d} against ${d} from the waveform`);
      assert.ok(Math.abs(r.p - per) <= tol * per, `${label} at ${r.t}: readout period ${r.p} against ${per}`);
      worst = Math.max(worst, Math.abs(r.d - d));
      n++;
    }
  }
  assert.ok(n >= 3, `${label}: ${n} frames compared`);
  return { n, cycles: out.length, worst, duty: (out.at(-1)[1] - out.at(-1)[0]) / (out.at(-1)[2] - out.at(-1)[0]), period: out.at(-1)[2] - out.at(-1)[0] };
}

// [example, part, output pin, reference pin, readout name, settle to, measure to, frame spacing]
const CASES = [
  ['power-management/tl494-buck-12v-to-5v.bsc', 'U1', 5, 1, 'GATE', 2e-3, 2.1e-3, 2e-8],
  ['switching-converters/led-driver-buck-constant-current.bsc', 'U1', 3, 1, 'GATE', 0.6e-3, 0.7e-3, 2e-8],
  ['power-management/tps40200-buck-bootstrap-driver.bsc', 'U2', 3, 4, 'HO', 2e-3, 2.05e-3, 1e-8],
  ['switching-converters/bidirectional-half-bridge-converter.bsc', 'U1', 4, 5, 'HO', 1e-3, 1.05e-3, 1e-8],
  ['switching-converters/bidirectional-half-bridge-converter.bsc', 'U1', 6, 3, 'LO', 1e-3, 1.05e-3, 1e-8],
  ['power-and-drives/isolated-gate-drivers-half-bridge-deadtime-buck.bsc', 'U2', 3, 4, 'OUT', 0.5e-3, 0.58e-3, 1e-8],
  ['vendor-chip-regulators/boost-uc3843-12v-24v-current-limit.bsc', 'U1', 5, 4, 'OUT', 4e-3, 4.1e-3, 2e-8],
  ['motors/h-bridge-speed-direction-ramp.bsc', 'U2', 4, 1, 'OUT1', 30e-3, 31e-3, 1e-7],
];

for (const [file, id, pin, ref, name, t0, t1, h] of CASES) {
  test(`${file} ${id} ${name}: the duty and period readouts are the output waveform's, in WASM and JS alike`, () => {
    const doc = example(file);
    const j = run('js', doc, id, pin, ref, name, t0, t1, h);
    const cj = compare(j, h, `JS ${id} ${name}`);
    if (!wasm) { console.log(`${file} ${name}: JS duty ${(cj.duty * 100).toFixed(3)} % (no WASM package: the WASM half and the parity are not run)`); return; }
    const w = run('wasm', doc, id, pin, ref, name, t0, t1, h);
    const cw = compare(w, h, `WASM ${id} ${name}`);
    // the two engines' readouts at the same frames
    let worst = 0;
    for (let k = 0; k < Math.min(w.length, j.length); k++) if (Math.abs(w[k].t - j[k].t) < 1e-15) worst = Math.max(worst, Math.abs(w[k].d - j[k].d));
    console.log(`${file} ${name}: WASM duty ${(cw.duty * 100).toFixed(3)} % period ${cw.period.toExponential(4)} s (${cw.cycles} cycles, ${cw.n} frames, worst ${cw.worst.toExponential(2)}); JS ${(cj.duty * 100).toFixed(3)} % (worst ${cj.worst.toExponential(2)}); JS - WASM readout ${worst.toExponential(2)}`);
    assert.ok(worst < 2e-3, `JS and WASM readouts differ by ${worst}`);
  });
}

test('the duty meter: a cycle at its rise, the level while it stands still, a fresh start at the operating point', async () => {
  const { DutyMeter } = await vite.ssrLoadModule('/src/engine/js/dutyMeter.ts');
  const m = new DutyMeter();
  m.reset(false);
  assert.deepEqual(m.read(0), [0, 0]);
  m.edge(1e-6, true);
  assert.deepEqual(m.read(1.5e-6), [1, 0], 'no full cycle yet: the level');
  m.edge(4e-6, false); m.edge(11e-6, true);
  const [d, p] = m.read(12e-6);
  assert.ok(Math.abs(d - 0.3) < 1e-12 && Math.abs(p - 1e-5) < 1e-18, `${d} ${p}`);
  assert.ok(Math.abs(m.read(11e-6 + 2.9e-5)[0] - 0.3) < 1e-12, 'three periods without an edge: still the last cycle');
  assert.deepEqual(m.read(11e-6 + 3.1e-5), [1, 0], 'stood still for more than three periods: the level (high)');
  m.reset(true);
  assert.deepEqual(m.read(1), [1, 0]);
});
