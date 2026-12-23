// The shared helpers of J6's node tests (ui/tests/js-fallback-j6.test.mjs imports every group file of ui/tests/j6, each
// group file imports this): one vite server for the JS engine, the WASM package (BSPICE_LIVE_PKG, else
// ui/src/engine/wasm/pkg; the tests skip without one), circuits built from parts, every accepted step of both engines with
// node voltages and pin currents, and the comparisons the tests use.
//   node --test ui/tests/js-fallback-j6.test.mjs        (all groups)
//   node --test ui/tests/j6/b.mjs                        (one group while it is written)
import { after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createServer } from '../vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
export const root = path.join(here, '..', '..', '..');
const vite = await createServer({ root: path.join(here, '..', '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false, watch: null }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
export const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
/** a module of ui/src through the same vite server (the JS engine's own instances) */
export const load = p => vite.ssrLoadModule(p);

const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', '..', 'src', 'engine', 'wasm', 'pkg');
export let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
export const noWasm = wasm ? false : 'no WASM package (BSPICE_LIVE_PKG or ui/src/engine/wasm/pkg)';
export const VT = 1.38064852e-23 / 1.6021766208e-19 * 300.15;

/** a part: id, type, pin points, parameters, other fields (variant) */
export const P = (id, type, pins, p = {}, extra = {}) => ({ id, type, pins, p, ...extra });
/** a circuit: wires as [x1, y1, x2, y2], labels as [name, [x, y]] */
export const doc = (name, dt, parts, wires, labels, sim = {}) => ({ bsc: 1, name, sim: { dt, ...sim }, parts, wires, labels: labels.map(([n, at]) => ({ name: n, at })), probes: [] });
/** an example circuit from examples/ (relative path without .bsc) */
export const example = rel => JSON.parse(fs.readFileSync(path.join(root, 'examples', rel + '.bsc'), 'utf8'));

/** Every accepted JS step to `stop`: rows [t, V(label)..., I(part pin)...], the last frame, the run's diagnostics and the
 *  load's. `pins` = [[part id, pin index], ...]. `allow` = load diagnostic codes that may appear (else errors, E_MODEL, W_OP
 *  fail the test). */
export function jsRun(d, stop, nets, pins = [], { allow = [] } = {}) {
  const e = new JsEngine();
  const load = e.load(structuredClone(d));
  assert.deepEqual(load.filter(x => !allow.includes(x.code) && (x.severity === 'error' || x.code === 'E_MODEL' || x.code === 'W_OP' || x.code === 'W_DC_CYCLE')), [], 'JS load');
  e.setDt(d.sim.dt);
  const keys = nets.map(n => { const l = d.labels.find(l => l.name === n); assert.ok(l, `label ${n}`); return l.at.join(','); });
  const ix = pins.map(([id, k]) => [d.parts.findIndex(p => p.id === id), k]);
  const rw = () => { const f = e.frame(); return [f.t, ...keys.map(k => f.nodeV[f.netOfPoint.get(k)]), ...ix.map(([i, k]) => f.pinI[i][k])]; };
  const out = [rw()], warn = [];
  e.onStep = () => out.push(rw());
  while (out[out.length - 1][0] < stop) { const r = e.advance(d.sim.dt * 50, 60000); assert.ok(!r.halted, JSON.stringify(r.diags)); warn.push(...r.diags); }
  return { rows: out, frame: e.frame(), warn, load, engine: e };
}
/** Every accepted WASM step to `stop`, the same rows, the last frame (t, extra) and the load's diagnostics */
export function wasmRun(d, stop, nets, pins = []) {
  const e = new wasm.Engine(JSON.stringify(d));
  const load = (() => { try { return JSON.parse(JSON.stringify(e.diags() ?? [])); } catch { return []; } })();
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
  const frame = e.frame(), extra = JSON.parse(JSON.stringify(frame.extra ?? {}));
  e.free();
  return { rows: out, frame: { t: frame.t, extra }, load };
}
/** column k of rows r at time t (linear between steps) */
export function at(r, t, k = 1) {
  let lo = 0, hi = r.length - 1;
  if (t <= r[0][0]) return r[0][k];
  if (t >= r[hi][0]) return r[hi][k];
  while (hi - lo > 1) { const m = (lo + hi) >> 1; if (r[m][0] <= t) lo = m; else hi = m; }
  const a = r[lo], b = r[hi];
  return b[0] === a[0] ? b[k] : a[k] + (b[k] - a[k]) * (t - a[0]) / (b[0] - a[0]);
}
/** the largest |JS - WASM| of column k at the WASM step times up to `stop`: [worst, when] */
export function worstAt(j, w, k, stop = Infinity) {
  let worst = 0, when = 0;
  const end = Math.min(stop, j[j.length - 1][0]);
  for (const r of w) if (r[0] <= end) { const d = Math.abs(at(j, r[0], k) - r[k]); if (!(d <= worst)) { worst = d; when = r[0]; } }
  return [worst, when];
}
/** every column of rows j within tol[k - 1] (or tol) of rows w at the WASM steps; names for the message */
export function assertClose(j, w, names, tol, stop = Infinity) {
  for (let k = 1; k <= names.length; k++) {
    const lim = Array.isArray(tol) ? tol[k - 1] : tol;
    const [worst, when] = worstAt(j, w, k, stop);
    assert.ok(worst <= lim, `${names[k - 1]} within ${lim} of WASM, worst ${worst} at ${when} s`);
  }
}
/** the times column k crosses lvl upwards / downwards (linear between steps) */
export const rising = (r, lvl, k = 1) => { const o = []; for (let i = 1; i < r.length; i++) { const a = r[i - 1][k] - lvl, b = r[i][k] - lvl; if (a < 0 && b >= 0) o.push(r[i - 1][0] + (r[i][0] - r[i - 1][0]) * a / (a - b)); } return o; };
export const falling = (r, lvl, k = 1) => { const o = []; for (let i = 1; i < r.length; i++) { const a = r[i - 1][k] - lvl, b = r[i][k] - lvl; if (a >= 0 && b < 0) o.push(r[i - 1][0] + (r[i][0] - r[i - 1][0]) * a / (a - b)); } return o; };
/** rows r from the time ts on, with the time counted from ts */
export const since = (r, ts) => r.filter(x => x[0] >= ts).map(x => [x[0] - ts, ...x.slice(1)]);

/** Both engines to t1, then `set` (id, key, value) in each, then on to t2: each engine's rows [t, V(label)...] and the time
 *  it took the value at */
export function withSet(d, names, t1, set, t2) {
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
