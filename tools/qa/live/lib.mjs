// Shared parts of the live-vs-Simulate suite (beta WP2): engines, the identity schedule, sampler runs, the signal
// classifier and the metrics. Headless, plain node: the WASM pkg loads with initSync, the JS fallback through vite
// ssrLoadModule, the native engine through the bs-live example crates/bs-live/examples/live_identity.rs.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createRequire } from 'node:module';
import crypto from 'node:crypto';

const here = path.dirname(fileURLToPath(import.meta.url));
export const root = path.resolve(here, '../../..');
export const posix = p => p.split(path.sep).join('/');

/** Temp folder of a run: BSPICE_TEST_TMP (the tier runner sets it), else D:/BetterSPICE-temp/live-suite on the release PC,
 *  else the system temp. Packages, native binaries and dumps go here, never into the repo. */
export const TMP = process.env.BSPICE_TEST_TMP
  ? path.join(process.env.BSPICE_TEST_TMP, 'live')
  : fs.existsSync('D:/BetterSPICE-temp') ? 'D:/BetterSPICE-temp/live-suite' : path.join(os.tmpdir(), 'bspice-live-suite');
export const PKG = process.env.BSPICE_LIVE_PKG || path.join(TMP, 'pkg');
export const NATIVE = process.env.BSPICE_LIVE_NATIVE || path.join(TMP, 'target', 'quick', 'examples', process.platform === 'win32' ? 'live_identity.exe' : 'live_identity');

/** `key = a; b` lines of the git-ignored local-tests.txt (files on this PC only); paths that do not exist are dropped. */
export function localPaths(key) {
  try {
    const line = fs.readFileSync(path.join(root, 'local-tests.txt'), 'utf8').split(/\r?\n/).find(l => l.split('=')[0].trim() === key);
    if (!line) return [];
    return line.slice(line.indexOf('=') + 1).split(';').map(s => s.trim()).filter(s => s && fs.existsSync(s)).map(posix);
  } catch { return []; }
}

/** FNV-1a 32 over little-endian f64s and UTF-8 strings (the same as the native driver). */
export class H {
  constructor() { this.h = 2166136261; }
  bytes(u8) { let h = this.h; for (let i = 0; i < u8.length; i++) { h ^= u8[i]; h = Math.imul(h, 16777619) >>> 0; } this.h = h; }
  str(s) { this.bytes(Buffer.from(s, 'utf8')); }
  /** Little-endian f64 bytes: an array, or a Float64Array view with no copy (the typed-array results of tranPick/tranArrays). */
  fs(arr) { if (arr instanceof Float64Array) { this.bytes(new Uint8Array(arr.buffer, arr.byteOffset, arr.byteLength)); return; } const f = Float64Array.from(arr); this.bytes(new Uint8Array(f.buffer)); }
  f(x) { this.fs([x]); }
  hex() { return this.h.toString(16).padStart(8, '0'); }
}

let wasm = null;
/** The WASM engine package (web target) built from the commit under test (build.mjs). */
export function loadWasm() {
  if (wasm) return wasm;
  const js = path.join(PKG, 'bs_wasm.js');
  if (!fs.existsSync(js)) throw new Error(`no WASM package in ${PKG}: run node tools/qa/live/build.mjs first`);
  return import(pathToFileURL(js).href).then(m => { m.initSync({ module: fs.readFileSync(path.join(PKG, 'bs_wasm_bg.wasm')) }); wasm = m; return m; });
}

let vite = null, viteCache = null;
/** A vite server in middleware mode for ssrLoadModule of ui/src (the JS fallback engine, core.ts, probe.ts). No file watcher:
 *  a test reads the sources once. */
export async function viteLoad(mod) {
  if (!vite) {
    const req = createRequire(path.join(root, 'ui', 'package.json'));
    const { createServer } = await import(pathToFileURL(req.resolve('vite')).href);
    // a cache folder of this process: the suite's workers (and any other vite on the PC) shared ui/node_modules/.vite and
    // renamed deps_temp_* over each other ("EPERM: operation not permitted, rename ... .vite\deps", LV-ERROR in a weekly
    // run, T1); in the temp folder it goes with the run
    viteCache = path.join(os.tmpdir(), `bs-live-vite-${process.pid}`);
    vite = await createServer({ root: path.join(root, 'ui'), appType: 'custom', logLevel: 'silent', cacheDir: viteCache, server: { middlewareMode: true, hmr: false, ws: false, watch: null }, optimizeDeps: { noDiscovery: true } });
    // vite keeps a file watcher even with watch null: its events (every write in the repo by a build or another run) took
    // 9 to 15 % of a JS engine run's time; the modules are read once, nothing needs it
    await vite.watcher?.close();
  }
  return vite.ssrLoadModule(mod);
}
export async function closeVite() { if (vite) { await vite.close(); vite = null; fs.rmSync(viteCache, { recursive: true, force: true }); } }

/** Every example circuit (repo-relative, sorted), the folders starting with _ left out. */
export function examples() {
  const out = [];
  const walk = d => { for (const f of fs.readdirSync(path.join(root, d), { withFileTypes: true })) { if (f.isDirectory()) { if (!f.name.startsWith('_')) walk(`${d}/${f.name}`); } else if (f.name.endsWith('.bsc')) out.push(`${d}/${f.name}`); } };
  walk('examples');
  return out.sort();
}
export const abs = rel => path.isAbsolute(rel) ? rel : path.join(root, rel);
export const readText = rel => fs.readFileSync(abs(rel), 'utf8');
export const short = rel => posix(rel).replace(/^examples\//, '').replace(/\.bsc$/, '');

/** The live and Simulate steps of a document, as core.ts (applyDt, circuitDt) and the Analysis defaults pick them. */
export function docTimes(doc, timebase) {
  const stop = doc.sim?.simulate?.stop ?? 5e-3;
  const maxStep = doc.sim?.simulate?.maxStep ?? stop / 1000;
  const speed = timebase ?? (doc.sim?.speed > 0 ? doc.sim.speed : 1e-3);
  const base = doc.sim?.dt > 0 ? doc.sim.dt : (speed > 0 ? Math.min(1e-2, Math.max(1e-12, speed / 600)) : 1e-5);
  const dtExact = Math.min(base, speed / 200), dtBal = Math.max(dtExact, speed / 200);
  return { stop, maxStep, speed, base, dtExact, dtBal };
}

/** Why a live run differs from Simulate by design for this document ('' = it should not): each is a known difference
 *  with its reason, checked by its own test (SET1 for the Setup gmin, ST1 for the start state, VS6 for vendor parts). The
 *  Setup's integration method (trap / gear / be) is not one: the live view runs what the document asks (LV-SET1). */
export function knownDifference(doc) {
  const s = doc.sim?.simulate ?? {};
  if (s.gmin !== undefined) return 'Setup gmin: live uses the default (D30, LV-SET1)';
  if (doc.sim?.start === 'rest') return 'sim.start rest: live starts at 0 V (LV-ST1)';
  return '';
}

/** The identity schedule (e2's with a step budget of BUDGET instead of 1e9, extended for LV-ED6 with `ext`): the same calls as the native driver, every answer
 *  hashed. `m` is the WASM module or native.ts's nativeModule. Returns the hash, or 'LOADERR'. */
export const BUDGET = 1e5;
/** Set by liveSchedule: a chunk used the whole BUDGET (the step collapsed: the session made almost no progress). */
export const scheduleInfo = { stalled: false };
export function liveSchedule(m, json, editJson, total, chunks, ext = false) {
  scheduleInfo.stalled = false;
  let e;
  try { e = new m.Engine(json); } catch { return 'LOADERR'; }
  const h = new H();
  const nop = e.netOfPoint();
  const vals = nop instanceof Map ? [...nop.values()] : Object.values(nop);
  const nets = [...new Set(vals.map(Number))].sort((a, b) => a - b).slice(0, 4);
  const np = e.partIds().length;
  const parts = []; for (let k = 0; k < Math.min(2, np); k++) parts.push((k | (k << 24)) >>> 0);
  e.setSampler(Int32Array.from(nets), Uint32Array.from(parts), total / 400);
  e.setLogic(Int32Array.from(nets.slice(0, 2)), Float64Array.from([2.5, 2.5]));
  const doc = JSON.parse(json);
  const res = (doc.parts || []).find(p => p.type === 'res');
  const cap = (doc.parts || []).find(p => p.type === 'cap');
  const take = () => { const n = e.sampledLen(); const out = new Float64Array(n); e.takeSamples(out); return out; };
  let smp = [], lg = [], dg = [];
  const absorb = () => {
    for (const x of take()) smp.push(x);
    for (const x of e.takeLogic()) lg.push(x);
    const d = e.takeDigital(); for (let k = 0; k < d.t.length; k++) dg.push(d.t[k], d.ch[k], d.value[k]);
  };
  const step = total / chunks;
  const tryCall = f => { try { f(); } catch { /* the native side ignores a refused call too */ } absorb(); };
  for (let k = 0; k < chunks; k++) {
    if (ext && k === 10 && res) tryCall(() => e.rampParam(res.id, 'r', 900.25, 2 * step, 4 * step));
    if (ext && k === 15 && cap && typeof cap.p?.c === 'number') tryCall(() => e.setParam(cap.id, 'c', cap.p.c * 1.1));
    if (k === 20 && res) tryCall(() => e.setParam(res.id, 'r', 1234.5));
    if (k === 30) tryCall(() => e.edit(editJson));
    const ms = k % 7 === 3 ? 37 : BUDGET;
    let r;
    try { r = e.advance(step, ms); } catch { h.str('ERR'); break; }
    if (r.steps >= BUDGET) scheduleInfo.stalled = true;
    absorb();
    h.f(r.t); h.f(r.steps);
    const fr = e.frame();
    absorb();
    h.f(fr.t); h.f(fr.dt); h.f(fr.iters);
    h.fs(fr.nodeV); h.fs(fr.pinIFlat);
    const tr = [];
    const x = fr.extra || {};
    for (const p of Object.keys(x)) for (const n of Object.keys(x[p])) tr.push([p, n, x[p][n]]);
    tr.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : a[1] < b[1] ? -1 : a[1] > b[1] ? 1 : 0));
    for (const [p, n, v] of tr) { h.str(p); h.str(n); h.f(v); }
    h.fs(smp); smp = []; h.fs(lg); lg = []; h.fs(dg); dg = [];
  }
  try { e.free?.(); } catch { /* freed */ }
  return h.hex();
}

/** Simulate's result hashed like the native driver's `tran`: time points, then each series' name and values. The values
 *  are hashed in batches of 2^20 numbers when they are typed arrays (tranArrays' result; subarray is a view, no copy). */
export function tranHash(w) {
  const h = new H();
  const feed = a => { if (a instanceof Float64Array && a.length > (1 << 20)) { for (let o = 0; o < a.length; o += 1 << 20) h.fs(a.subarray(o, Math.min(a.length, o + (1 << 20)))); } else h.fs(a); };
  feed(w.t);
  for (const s of w.series) { h.str(s.name); feed(s.values); }
  return h.hex();
}

/** The live engine run the scope's way: a sampler row on every engine step (bin below any step) for the named V(net)
 *  and I(part) signals, plus the t = 0 frame. Returns { t, s: {name: Float64Array}, steps, stopped }. */
export function runRows(eng, stop, names, { chunks = 200, wallMs = 120000 } = {}) {
  const nn = eng.netNames(); const ids = [...eng.partIds()];
  const chans = []; const nets = [], parts = [];
  for (const n of names) {
    const mv = /^V\((.*)\)$/.exec(n), mi = /^I\((.*)\)$/.exec(n);
    if (mv) { const k = nn.indexOf(mv[1]); if (k >= 0) { chans.push([n, 'v', nets.length]); nets.push(k); } }
    else if (mi) { const k = ids.indexOf(mi[1]); if (k >= 0) { chans.push([n, 'i', parts.length]); parts.push(k >>> 0); } }
  }
  eng.setSampler(Int32Array.from(nets), Uint32Array.from(parts), 1e-300);
  const W = 1 + nets.length + parts.length; let buf = new Float64Array(1 << 16), len = 0;
  const f0 = eng.frame();
  buf.set([f0.t, ...nets.map(k => f0.nodeV[k]), ...parts.map(k => f0.pinI[k] ? f0.pinI[k][0] : NaN)], 0); len = W;
  const w0 = performance.now(); let steps = 0, stopped = null, t = 0, lastT = 0;
  while (t < stop) {
    const r = eng.advance(stop / chunks, 1e9); steps += r.steps; t = r.t;
    const n = eng.sampledLen(); if (len + n > buf.length) { const nb = new Float64Array(Math.max(buf.length * 2, len + n)); nb.set(buf.subarray(0, len)); buf = nb; }
    eng.takeSamples(buf.subarray(len, len + n)); len += n;
    if (r.stopped) { stopped = (r.diags || []).map(d => d.code).join(',') || 'STOPPED'; break; }
    if (t === lastT && r.steps === 0) { stopped = 'NO_PROGRESS'; break; }
    lastT = t;
    if (performance.now() - w0 > wallMs) { stopped = 'TIMEOUT'; break; }
  }
  const N = len / W; const T = new Float64Array(N); for (let k = 0; k < N; k++) T[k] = buf[k * W];
  const s = {};
  for (const [n, kind, j] of chans) { const c = 1 + (kind === 'v' ? j : nets.length + j); const v = new Float64Array(N); for (let k = 0; k < N; k++) v[k] = buf[k * W + c]; s[n] = v; }
  return { t: T, s, steps, stopped };
}

/** The JS fallback run to `stop` with frames every `dt` (it takes whole fixed steps; the caller carries the remainder,
 *  as core.ts does). Signals by label name: V(LABEL) only. */
export function runJs(js, doc, stop, dt, names, { wallMs = 60000, maxFrames = 200000, pause = null } = {}) {
  const fr0 = js.frame();
  const at = new Map(); for (const l of doc.labels ?? []) if (!at.has(l.name)) at.set(l.name, l.at.join(','));
  const ids = doc.parts.map(p => p.id);
  const pick = [];
  for (const n of names) {
    const mv = /^V\((.*)\)$/.exec(n), mi = /^I\((.*)\)$/.exec(n);
    if (mv && at.has(mv[1])) pick.push([n, 'v', at.get(mv[1])]);
    else if (mi && ids.includes(mi[1])) pick.push([n, 'i', ids.indexOf(mi[1])]);
  }
  const t = [], s = Object.fromEntries(pick.map(p => [p[0], []]));
  const grab = f => {
    t.push(f.t);
    for (const [n, kind, key] of pick) {
      if (kind === 'v') { const k = f.netOfPoint.get(key); s[n].push(k === undefined ? NaN : f.nodeV[k]); }
      else s[n].push(f.pinI[key] ? f.pinI[key][0] : NaN);
    }
  };
  grab(fr0);
  // every accepted step, as runRows samples the WASM engine (after an event the JS engine takes steps of EVENT_TOL and up
  // inside one frame: a frame per advance saw an output edge as a ramp over the whole frame)
  if ('onStep' in js) js.onStep = () => grab(js.frame());
  const frames = Math.min(maxFrames, Math.ceil(stop / dt));
  const chunk = stop / frames;
  // pause: { everyMs, fn } runs fn (a calibration slice) every everyMs of the run's wall time; its time is not the run's.
  // fn may answer 'stop' (the run is over its budget). wallMs is the run's own time.
  let acc = 0, zero = 0, stopped = null, steps = 0, paused = 0; const w0 = performance.now(); let lastPause = w0;
  while (t[t.length - 1] < stop * (1 - 1e-9)) {
    acc += chunk;
    const a = js.advance(acc, 1e6); acc -= a.simTime; steps += a.steps ?? 0;
    if (a.halted) { stopped = (a.diags ?? []).map(d => d.code).join(',') || 'HALTED'; break; }
    zero = a.steps ? 0 : zero + 1; if (zero > 1000) { stopped = 'NO_PROGRESS'; break; }
    if (a.steps && !js.onStep) grab(js.frame());
    const now = performance.now();
    if (now - w0 - paused > wallMs) { stopped = 'TIMEOUT'; break; }
    if (pause && now - lastPause >= pause.everyMs) {
      const r = pause.fn(now - w0 - paused);
      const after = performance.now(); paused += after - now; lastPause = after;
      if (r === 'stop') { stopped = 'TIMEOUT'; break; }
    }
  }
  if ('onStep' in js) js.onStep = null;
  for (const n of Object.keys(s)) s[n] = Float64Array.from(s[n]);
  return { t: Float64Array.from(t), s, steps, stopped, wallMs: performance.now() - w0 - paused };
}

/** The idle reference of a calibration slice (LV-JS1's timing under load, tests/accuracy.mjs js1): the least median of a
 *  run's slices so far for the same `what` (the slice's circuit and the hash of the JS engine's sources, jsEngineHash) on
 *  this machine (CPU model, Node version), kept in the live build cache (calib.json). null when there is none yet. */
const calibFile = () => path.join(process.env.BS_LIVE_CACHE || (fs.existsSync('D:/BetterSPICE-temp') ? 'D:/BetterSPICE-temp/live-cache' : path.join(os.tmpdir(), 'bspice-live-cache')), 'calib.json');
const calibKey = what => `${what} | ${os.cpus()[0]?.model ?? 'cpu'} | node ${process.version}`;
export function calibRef(what) {
  try { const v = JSON.parse(fs.readFileSync(calibFile(), 'utf8'))[calibKey(what)]; return v > 0 ? v : null; } catch { return null; }
}
/** Keep this run's median slice time (ms) as the reference of `what` when it is less than the one kept. */
export function keepCalib(what, median) {
  if (!(median > 0)) return;
  const file = calibFile(), key = calibKey(what);
  let all = {};
  try { all = JSON.parse(fs.readFileSync(file, 'utf8')); } catch { /* none yet */ }
  if (all[key] > 0 && all[key] <= median) return;
  all[key] = median;
  try { fs.mkdirSync(path.dirname(file), { recursive: true }); const tmp = `${file}.${process.pid}`; fs.writeFileSync(tmp, JSON.stringify(all, null, 1)); fs.renameSync(tmp, file); } catch { /* a read-only cache: the next run measures again */ }
}

/** Hash of the JS engine's sources (ui/src/engine/js and the modules it reads): a calibration reference is kept per version. */
export function jsEngineHash() {
  const h = crypto.createHash('sha1');
  const walk = d => { for (const f of fs.readdirSync(d, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) { const q = path.join(d, f.name); if (f.isDirectory()) walk(q); else if (/\.ts$/.test(f.name)) h.update(f.name).update(fs.readFileSync(q)); } };
  walk(path.join(root, 'ui', 'src', 'engine', 'js'));
  return h.digest('hex').slice(0, 12);
}

/** WASM Simulate as { t, s: {name: values} }. */
export function tranRun(m, json, stop, maxStep) {
  const w = m.tran(json, stop, maxStep);
  return { t: w.t, s: Object.fromEntries(w.series.map(x => [x.name, x.values])), raw: w };
}

/** WASM Simulate as { t, s } keeping only `names` (`m.tranPick`): a long run of every signal is over the size budget
 *  of one JSON text (E_RESULT_SIZE), and a check compares a handful of signals. A name the run does not have is left
 *  out of s. */
export function tranPickRun(m, json, stop, maxStep, names) {
  const w = m.tranPick(json, stop, maxStep, names), s = {};
  names.forEach((n, k) => { if (w.series[k]) s[n] = w.series[k]; });
  return { t: w.t, s };
}

// ---------------------------------------------------------------- the classifier and the metrics

export const interp = (x, v, t) => {
  let lo = 0, hi = x.length - 1;
  if (t <= x[0]) return v[0]; if (t >= x[hi]) return v[hi];
  while (hi - lo > 1) { const k = (lo + hi) >> 1; if (x[k] <= t) lo = k; else hi = k; }
  const w = (t - x[lo]) / ((x[hi] - x[lo]) || 1); return v[lo] + (v[hi] - v[lo]) * w;
};

/** The tolerances of the catalogue (.claude/agent-reports/b2-live-vs-sim.md section 6), as fractions of the reference
 *  signal's range. `exact`: the live step at most Simulate's default; `balanced`: the worst Balanced step
 *  (timebase / 200); `js`: the JS fallback against WASM live. */
export const TOL = {
  exact: { smoothV: 0.005, smoothI: 0.01, mean: 0.002, swLevel: 0.02, swEdgeSteps: 2, swMean: 0.005, swRipple: 0.005, oscPeriod: 0.005, oscDuty: 0.01, oscAmp: 0.01, oscMean: 0.005 },
  balanced: { smoothV: 0.02, smoothI: 0.04, mean: 0.02, swLevel: 0.08, swEdgeSteps: 2, swMean: 0.03, swRipple: 0.03, oscPeriod: 0.02, oscDuty: 0.04, oscAmp: 0.04, oscMean: 0.03, minStepsPerPeriod: 20 },
  js: { smoothV: 0.02, smoothI: 0.04, mean: 0.02, swLevel: 0.02, swEdgeSteps: 2, swMean: 0.02, swRipple: 0.02, oscPeriod: 0.01, oscDuty: 0.02, oscAmp: 0.02, oscMean: 0.02 },
};
/** Window of every comparison: [2 %, 100 %] of the stop time on 1001 points; the time shift allowed ("tube") is 3 steps
 *  of the larger of the two runs' max steps. Oscillator metrics start after the third period. */
export const WINDOW = { from: 0.02, points: 1001, tubeSteps: 3, skipPeriods: 3, minPeriods: 5 };

/** Scale of a signal: its range in the window, at least 1 % of its magnitude and 1 mV / 1 uA. */
export function scaleOf(name, v) {
  let mn = Infinity, mx = -Infinity; for (const x of v) { if (x < mn) mn = x; if (x > mx) mx = x; }
  const floor = name.startsWith('I(') ? 1e-6 : 1e-3;
  return { mn, mx, scale: Math.max(mx - mn, 0.01 * Math.max(Math.abs(mx), Math.abs(mn)), floor) };
}

/** Rising mid-level crossings with 10 % hysteresis (the scope's trace-stats rule), interpolated. */
export function crossings(t, v, t0, mid, swing) {
  const lo = mid - 0.1 * swing, hi = mid + 0.1 * swing; const up = [], down = [];
  let armedUp = false, armedDn = false;
  for (let k = 1; k < t.length; k++) {
    if (t[k] < t0) continue;
    const y = v[k], p = v[k - 1];
    if (y < lo) armedUp = true; if (y > hi) armedDn = true;
    if (armedUp && p < mid && y >= mid) { up.push(t[k - 1] + (t[k] - t[k - 1]) * (mid - p) / ((y - p) || 1)); armedUp = false; }
    if (armedDn && p >= mid && y < mid) { down.push(t[k - 1] + (t[k] - t[k - 1]) * (mid - p) / ((y - p) || 1)); armedDn = false; }
  }
  return { up, down };
}

/** Period, duty, amplitude and mean level after `skip` periods (null when fewer than `minPeriods`, by default
 *  WINDOW.minPeriods, remain). The mean is over the whole periods from the first to the last counted rising crossing, so
 *  it does not depend on the phase (beta hunt HM2-6: without it an error that only moves an oscillating node's DC level
 *  passed). */
export function oscMetrics(t, v, stop, skip = WINDOW.skipPeriods, minPeriods = WINDOW.minPeriods) {
  const t0 = stop * WINDOW.from;
  let mn = Infinity, mx = -Infinity; for (let k = 0; k < t.length; k++) if (t[k] >= t0) { if (v[k] < mn) mn = v[k]; if (v[k] > mx) mx = v[k]; }
  const mid = (mn + mx) / 2, sw = mx - mn;
  const c = crossings(t, v, t0, mid, sw);
  if (c.up.length < skip + minPeriods + 1) return null;
  const up = c.up.slice(skip);
  const period = (up[up.length - 1] - up[0]) / (up.length - 1);
  let hiT = 0;
  for (let k = 1; k < t.length; k++) {
    const a = Math.max(t[k - 1], up[0]), b = Math.min(t[k], up[up.length - 1]);
    if (b > a && (v[k - 1] + v[k]) / 2 >= mid) hiT += b - a;
  }
  let amn = Infinity, amx = -Infinity; for (let k = 0; k < t.length; k++) if (t[k] >= up[0]) { if (v[k] < amn) amn = v[k]; if (v[k] > amx) amx = v[k]; }
  const a = up[0], b = up[up.length - 1];
  let s = 0, pt = a, pv = interp(t, v, a);
  for (let k = 1; k < t.length && pt < b; k++) {
    if (t[k] <= a) continue;
    const tk = Math.min(t[k], b), vk = t[k] > b ? interp(t, v, b) : v[k];
    if (tk > pt) s += (pv + vk) / 2 * (tk - pt);
    pt = tk; pv = vk;
  }
  return { period, duty: hiT / (b - a), amp: amx - amn, mean: s / (b - a), n: up.length - 1 };
}

/** Independent periodic sources of a document (any part with a frequency or a period, and a microcontroller's periodic
 *  outputs: mcuDrives, the internal clocks of controller parts: clockDrives): a periodic signal in a circuit without one is free running (an oscillator), else it is driven
 *  (switching). */
/** A pulse source that starts no second period before `stop` (delay + period at or past it) is a step or a single
 *  pulse in the run, not a periodic drive (beta hunt HM2-5, HL8: colpitts-oscillator-bjt powers up through a vpulse of
 *  period 20 s in a 60 us run, and its free oscillation was judged as driven). The part's defaults as driveOf. */
export function pulseRepeats(p, stop = Infinity) {
  if (p.type !== 'vpulse' && p.type !== 'ipulse') return true;
  const q = p.p || {}, n = (v, d) => (typeof v === 'number' && Number.isFinite(v) ? v : d);
  return Math.max(n(q.delay, 0), 0) + n(q.period, 1e-5) < stop;
}

/** Whether a circuit has a periodic drive within a run to `stop` (a source of a periodic waveform, a part with a
 *  frequency or period, a controller's clock, an MCU's periodic output). */
export function hasDrive(doc, stop = Infinity) {
  return (doc.parts || []).some(p => {
    const q = p.p || {};
    if (!pulseRepeats(p, stop)) return false;
    return /^(vsin|isin|vpulse|ipulse|vpwl|ipwl|vsquare|vfunc|ifunc|clock|vclock|pwm|vam|vfm|funcgen|vsffm|vnoise)$/.test(p.type)
      || ['freq', 'period', 'per', 'f'].some(k => typeof q[k] === 'number' && q[k] > 0);
  }) || clockDrives(doc).length > 0 || mcuDrives(doc).length > 0;
}

const num = (q, k, d) => (typeof q?.[k] === 'number' && Number.isFinite(q[k]) ? q[k] : d);
/** The internal clocks of a document's controller parts, as their Rust models run them: the fixed-frequency modes of
 *  pwmctl (vmode, cmode: ctrl_pwm.rs, a tick every 1 / fsw; hyst, cot, pfc_tm, qr and llc take their timing from the
 *  circuit and are not clocks), ledctl, buckic, boostic and offline at fsw, a switching reg block's ripple at fsw
 *  (ics.rs Reg, ripple > 0), the ctrl block's sample clock fs (ctrl.rs), an fsm with clk > 0 (fsm.rs), a uc384x's RT/CT
 *  oscillator (ctrl_uc.rs, its period set by the circuit's RT and CT: NaN here) and the clocks of a subcircuit's equivalent
 *  parts. Each switches
 *  at its own period whatever the circuit does, as a pulse source does. [{ part, what, period }] */
export function clockDrives(doc) {
  const out = [];
  for (const p of doc.parts || []) {
    const q = p.p || {}, at = (what, f) => { if (f > 0) out.push({ part: p.id, what, period: 1 / f }); };
    switch (p.type) {
      case 'pwmctl': if (['vmode', 'cmode'].includes(p.variant ?? 'vmode')) at(`${p.variant ?? 'vmode'} clock`, num(q, 'fsw', 2e5)); break;
      case 'ledctl': at('clock', num(q, 'fsw', 1e5)); break;
      case 'buckic': at('clock', num(q, 'fsw', 5e5)); break;
      case 'boostic': at('clock', num(q, 'fsw', 1.2e6)); break;
      case 'offline': at('clock', num(q, 'fsw', 65e3)); break;
      case 'reg': { const k = typeof q.kind === 'string' && q.kind.trim() ? q.kind.trim() : p.variant ?? 'ldo'; if (['buck', 'boost', 'buckboost', 'iso'].includes(k) && num(q, 'ripple', 0.02) > 0) at('ripple clock', Math.max(num(q, 'fsw', 5e5), 1)); break; }
      case 'ctrl': at('sample clock', Math.max(num(q, 'fs', 1e5), 1e-3)); break;
      case 'fsm': if (num(q, 'clk', 0) > 0) at('clock', num(q, 'clk', 0)); break;
      // ctrl_uc.rs Uc384x: the RT/CT oscillator runs from VREF through the circuit's RT and CT whatever the power stage
      // does (its period is set by those two parts, not by a parameter of the controller)
      case 'uc384x': out.push({ part: p.id, what: 'RT/CT oscillator', period: NaN }); break;
      // a subcircuit runs as its equivalent's parts in the live engines (subckt.rs Equiv): their clocks are its clocks
      case 'subckt': {
        let e = q.equiv; if (typeof e === 'string') { try { e = JSON.parse(e); } catch { e = null; } }
        const units = e && typeof e === 'object' ? (e.type === 'multi' && Array.isArray(e.units) ? e.units : [e]) : [];
        for (const u of units) if (u && typeof u.type === 'string' && u.type !== 'subckt') out.push(...clockDrives({ parts: [{ id: p.id, type: u.type, variant: u.variant, p: u.p ?? {} }] }));
        break;
      }
    }
  }
  return out;
}

let mcuLang = null;
/** The MCU-language compiler (ui/src/engine/js/j2/mcu-lang.ts compile, the port of mcu_lang.rs, and the language test of
 *  editor/symbols/mcu-code.ts) that mcuDrives reads a program with. Load it once before classifying a circuit with an mcu. */
export async function loadMcuLang() {
  if (!mcuLang) mcuLang = { compile: (await viteLoad('/src/engine/js/j2/mcu-lang.ts')).compile, detect: (await viteLoad('/src/editor/symbols/mcu-code.ts')).detectLang };
}

/** The periodic outputs of a document's microcontrollers, from their programs in the MCU language (mcu_run.rs): a pwm
 *  pin switches at its frequency, an every block that writes a pin or sends on a bus runs at its period, both from the
 *  chip's own clock and not from the circuit, as a pulse source does. [{ part, what, period }] */
export function mcuDrives(doc) {
  const out = [];
  for (const p of doc.parts || []) {
    if (p.type !== 'mcu') continue;
    const code = p.p?.code;
    // without a program in the MCU language: the gpio pwm modes (models_b.rs Gpio), and a Rhai program on a pinmap runs
    // on the ctrl block's sample clock (mcu.rs Mcu)
    const gp = p.p?.gpio, modes = gp && typeof gp === 'object' ? Object.values(gp).map(String) : typeof gp === 'string' ? gp.split(/\s+/).map(t => t.replace(/^[^=:]*[=:]/, '')) : [];
    const gpio = () => { for (const m of modes) { const w = m.trim().toLowerCase().split(/[: ,/@]/).filter(Boolean); if (w[0] === 'pwm') { const f = /^[0-9.eE+-]+$/.test(w[1] ?? '') ? Number(w[1]) : 1e3, d = /^[0-9.eE+-]+$/.test(w[2] ?? '') ? Number(w[2]) : 0.5; if (f > 0 && d > 0 && d < 1) out.push({ part: p.id, what: 'gpio pwm', period: 1 / f }); } } };
    if (typeof code !== 'string' || !code.trim()) { gpio(); continue; }
    if (!mcuLang) throw new Error('lib.mjs mcuDrives: await loadMcuLang() before classifying a circuit with an mcu');
    if (mcuLang.detect(code, p.p?.lang) !== 'mcu') {
      gpio();
      const pm = p.p?.pinmap;
      if (pm && typeof pm === 'object' && Object.keys(pm).length) out.push({ part: p.id, what: 'ctrl sample clock', period: 1 / Math.max(num(p.p, 'fs', 1e5), 1e-3) });
      continue;
    }
    let prog; try { prog = mcuLang.compile(code); } catch { continue; }
    for (const d of prog.pins) if (d.kind.k === 'pwm' && d.kind.freq > 0) out.push({ part: p.id, what: `pwm ${d.name}`, period: 1 / d.kind.freq });
    for (const th of prog.threads) {
      if (th.trig.k === 'every' && th.trig.per > 0 && th.code.some(i => i.k === 'set' || i.k === 'level' || i.k === 'send')) out.push({ part: p.id, what: 'every', period: th.trig.per });
    }
  }
  return out;
}

/** The drive of a driven circuit: the period of its pulse-shaped periodic sources (vpulse / ipulse, and vfunc / ifunc
 *  through engine/funcgen.ts `funcShape`, `FG` that module) taken together (their least common multiple, from 64 periods
 *  on none), and the times of their fast edges (a rise or fall under a tenth of the period: a pulse's two edges, a
 *  sawtooth's reset) up to `stop`. null when the circuit has no such source. */
export function driveOf(doc, stop, FG) {
  const shapes = [];
  for (const p of doc.parts || []) {
    const q = p.p || {};
    if (p.type === 'vpulse' || p.type === 'ipulse') {
      // a pulse that does not repeat in the run is no part of the drive's period
      if (!pulseRepeats(p, stop)) continue;
      // the part's defaults (devices.ts Vpulse spec)
      const n = (v, d) => (typeof v === 'number' && Number.isFinite(v) ? v : d);
      shapes.push({ delay: n(q.delay, 0), rise: n(q.rise, 1e-9), fall: n(q.fall, 1e-9), width: n(q.width, 5e-6), period: n(q.period, 1e-5) });
    } else if (p.type === 'vfunc' || p.type === 'ifunc') {
      const s = FG.funcShape(q, p.variant, p.type === 'ifunc');
      if (s.kind === 'pulse') shapes.push(s);
    }
  }
  const sh = shapes.filter(s => s.period > 0 && Number.isFinite(s.period));
  if (!sh.length) return null;
  let W = sh[0].period;
  for (const s of sh.slice(1)) {
    let k = 1; while (k <= 64 && Math.abs(Math.round(k * W / s.period) * s.period - k * W) > 1e-9 * k * W) k++;
    if (k > 64) return null;
    W *= k;
  }
  const edges = [];
  for (const s of sh) for (let k = Math.floor(-s.delay / s.period); s.delay + k * s.period <= stop; k++) {
    const b = s.delay + k * s.period;
    if (s.rise < 0.1 * s.period) edges.push(b);
    if (s.fall < 0.1 * s.period) edges.push(b + s.rise + s.width);
  }
  return { W, edges: [...new Set(edges.filter(t => t >= 0 && t <= stop))].sort((a, b) => a - b) };
}

/** The figures of a driven signal that do not depend on the detail of its edges and rings: the mean and the rms about
 *  it over every whole drive period in the window [WINDOW.from stop, stop] (periods counted from t = 0), the mean of the
 *  last quarter (the settled value), and its edge time after each drive edge te: where the signal is clearly on one side
 *  of the mid level at te (beyond the 10 % band of `crossings`), the first time from te on that it is at or past the mid
 *  level, when that is within a tenth of the drive period (else NaN: the drive moves it no further than its ring).
 *  `mid` and `swing` from the reference, and `side` (the side of each drive edge, -1, 0 or 1) from the reference's own
 *  figures, so every run is timed against the transition the reference makes. */
export function drivenFigures(t, v, stop, drive, mid, swing, side = null) {
  const { W, edges } = drive, t0 = stop * WINDOW.from;
  const at = (T, a) => { let lo = 0, hi = T.length - 1; while (hi - lo > 1) { const m = (lo + hi) >> 1; if (T[m] <= a) lo = m; else hi = m; } return lo; };
  const mean = [], rms = [];
  for (let a = Math.ceil(t0 / W - 1e-9) * W; a + W <= stop * (1 + 1e-12); a += W) {
    const b = a + W; let s = 0, s2 = 0, pt = a, pv = interp(t, v, a);
    for (let k = at(t, a) + 1; k < t.length && pt < b; k++) {
      const tk = Math.min(t[k], b), vk = t[k] > b ? interp(t, v, b) : v[k];
      if (tk > pt) { const h = tk - pt; s += (pv + vk) / 2 * h; s2 += (pv * pv + pv * vk + vk * vk) / 3 * h; }
      pt = tk; pv = vk;
    }
    const m = s / W; mean.push(m); rms.push(Math.sqrt(Math.max(0, s2 / W - m * m)));
  }
  let q = 0, w = 0, pt = 0.75 * stop, pv = interp(t, v, pt);
  for (let k = at(t, pt) + 1; k < t.length && pt < stop; k++) { const tk = Math.min(t[k], stop), vk = t[k] > stop ? interp(t, v, stop) : v[k]; if (tk > pt) { q += (pv + vk) / 2 * (tk - pt); w += tk - pt; } pt = tk; pv = vk; }
  const de = edges.filter(x => x >= t0 && x <= 0.98 * stop);
  const sides = side ?? de.map(te => { const d = interp(t, v, te) - mid; return Math.abs(d) > 0.1 * swing ? Math.sign(d) : 0; });
  const edge = de.map((te, i) => {
    const sd = sides[i]; if (!sd) return NaN;
    const end = te + 0.1 * W;
    let pt = te, pv = interp(t, v, te);
    if (sd * (pv - mid) <= 0) return te;
    for (let k = at(t, te) + 1; k < t.length && pt < end; k++) {
      const tk = t[k], vk = v[k];
      if (tk > pt && sd * (vk - mid) <= 0) { const x = pt + (tk - pt) * (mid - pv) / ((vk - pv) || 1); return x < end ? x : NaN; }
      pt = tk; pv = vk;
    }
    return NaN;
  });
  return { mean, rms, settled: w > 0 ? q / w : NaN, edge, side: sides };
}

/** The numerical noise floor of a signal's total variation, as a fraction of its scale (classify). */
export const NOISE_TV = 1e-9;
/** Total variation sum |v[k] - v[k-1]| over the samples from t0 on. */
export function windowTv(t, v, t0) {
  let s = 0; for (let k = 1; k < t.length; k++) if (t[k - 1] >= t0) s += Math.abs(v[k] - v[k - 1]);
  return s;
}

/** Class of a reference signal: 'smooth' (no edge), 'switching' (edges, driven), 'oscillator' (periodic, free running). */
export function classify(name, t, v, stop, step, doc) {
  const t0 = stop * WINDOW.from; const { mn, mx, scale } = scaleOf(name, v);
  // a swing under 1e-4 of the signal's scale is round-off or settling, not a waveform (a DC LED node moved by 3e-15 V
  // counted as an oscillator, and its period was compared): it is smooth, and the pointwise limit (2e-2 of the scale for
  // the JS engine, 5e-3 for Exact) bounds it with room to spare
  const sw = mx - mn; if (!(sw > 1e-4 * scale)) return 'smooth';
  // a signal that is constant in the window up to round-off is not a waveform there either, whatever it did before: its
  // total variation over the window below NOISE_TV of its scale (an idle UART TX line driven high moved by 5.5e-14 V in
  // WASM, and the crossings of that noise about its own mean counted as an oscillation)
  if (!(windowTv(t, v, t0) > NOISE_TV * scale)) return 'smooth';
  // an edge: the signal crosses half its range within 3 reference steps somewhere
  let edge = false;
  for (let k = 1, j = 0; k < t.length && !edge; k++) {
    if (t[k] < t0) continue;
    while (t[k] - t[j] > 3 * step) j++;
    let a = Infinity, b = -Infinity; for (let q = j; q <= k; q++) { if (v[q] < a) a = v[q]; if (v[q] > b) b = v[q]; }
    if (b - a > 0.5 * sw) edge = true;
  }
  const osc = oscMetrics(t, v, stop);
  if (osc && !hasDrive(doc, stop)) return 'oscillator';
  return edge ? 'switching' : 'smooth';
}

/** Compare one signal of a run with the reference. Returns { cls, ok, worst metric, details }. `step` is the larger of
 *  the two max steps (tube and edge limits), `tol` one of TOL. */
export function compareSignal(name, ref, got, stop, step, tol, doc, liveStep, as = null) {
  const rv = ref.s[name], gv = got.s[name];
  const sc = scaleOf(name, rv); const scale = sc.scale;
  // `as`: the class to compare in instead of the reference's own (LV-JS2's signals whose swing is within the limit)
  const cls = as ?? classify(name, ref.t, rv, stop, step, doc);
  const out = { name, cls, scale: +scale.toPrecision(4) };
  const fails = [];
  let ratio = 0; const lim = (v, l) => { const r = Number.isFinite(v) ? v / l : Infinity; if (r > ratio) ratio = r; return v > l || !Number.isFinite(v); };
  const tube = WINDOW.tubeSteps * step;
  const pointwise = () => {
    let emax = 0, tAt = 0;
    for (let k = 0; k < WINDOW.points; k++) {
      const t = stop * (WINDOW.from + (1 - WINDOW.from) * k / (WINDOW.points - 1));
      const a = interp(ref.t, rv, t); let d = Math.abs(a - interp(got.t, gv, t));
      for (let j = -5; j <= 5 && d > 0; j++) d = Math.min(d, Math.abs(a - interp(got.t, gv, t + tube * j / 5)));
      if (!(d <= emax)) { emax = Number.isFinite(d) ? d : Infinity; tAt = t; }
    }
    return { err: emax / scale, at: tAt / stop };
  };
  // mean and p-p over exactly [0.75 stop, stop] on both runs (the live run may end a step past stop)
  const a0 = 0.75 * stop;
  const meanQ = (T, V) => {
    let s = 0, w = 0, pt = a0, pv = interp(T, V, a0);
    for (let k = 0; k < T.length; k++) { if (T[k] <= a0) continue; const tk = Math.min(T[k], stop), vk = T[k] > stop ? interp(T, V, stop) : V[k]; s += (pv + vk) / 2 * (tk - pt); w += tk - pt; pt = tk; pv = vk; if (T[k] >= stop) break; }
    return w > 0 ? s / w : NaN;
  };
  const ppQ = (T, V) => { let a = interp(T, V, a0), b = a; for (let k = 0; k < T.length; k++) if (T[k] >= a0 && T[k] <= stop) { if (V[k] < a) a = V[k]; if (V[k] > b) b = V[k]; } return b - a; };
  if (cls === 'oscillator') {
    const a = oscMetrics(ref.t, rv, stop), b = oscMetrics(got.t, gv, stop);
    if (!b) { ratio = Infinity; fails.push('live does not keep oscillating'); out.osc = { ref: a }; }
    else {
      const stepsPer = liveStep > 0 ? a.period / liveStep : Infinity;
      out.osc = { period: +((b.period - a.period) / a.period).toExponential(2), duty: +(b.duty - a.duty).toFixed(4), amp: +((b.amp - a.amp) / scale).toFixed(4), mean: +((b.mean - a.mean) / scale).toFixed(4), stepsPerPeriod: Math.round(stepsPer) };
      if (tol.minStepsPerPeriod && stepsPer < tol.minStepsPerPeriod) out.note = `period spans ${Math.round(stepsPer)} live steps (< ${tol.minStepsPerPeriod}): only "keeps oscillating" is checked`;
      else {
        if (lim(Math.abs(b.period - a.period) / a.period, tol.oscPeriod)) fails.push(`period ${out.osc.period} > ${tol.oscPeriod}`);
        if (lim(Math.abs(b.duty - a.duty), tol.oscDuty)) fails.push(`duty ${out.osc.duty} > ${tol.oscDuty}`);
        if (lim(Math.abs(b.amp - a.amp) / scale, tol.oscAmp)) fails.push(`amplitude ${out.osc.amp} > ${tol.oscAmp}`);
        // the level: the mean over whole periods (a current twice the limit, as a switching signal's mean)
        const kM = name.startsWith('I(') ? 2 : 1;
        if (lim(Math.abs(b.mean - a.mean) / scale, kM * tol.oscMean)) fails.push(`mean ${out.osc.mean} > ${kM * tol.oscMean}`);
      }
    }
  } else if (cls === 'switching') {
    const pw = pointwise(); out.level = +pw.err.toFixed(4); out.at = +pw.at.toFixed(3);
    const dm = Math.abs(meanQ(got.t, gv) - meanQ(ref.t, rv)) / scale, dr = Math.abs(ppQ(got.t, gv) - ppQ(ref.t, rv)) / scale;
    out.mean = +dm.toFixed(4); out.ripple = +dr.toFixed(4);
    // currents: twice the voltage limits (as for smooth signals), and no edge times or ripple: a current's edges and
    // spikes follow the node voltages, whose edges are checked
    const isI = name.startsWith('I('), kI = isI ? 2 : 1;
    if (lim(pw.err, kI * tol.swLevel)) fails.push(`level ${out.level} > ${kI * tol.swLevel} (tube ${WINDOW.tubeSteps} steps) at ${out.at} of stop`);
    if (lim(dm, kI * tol.swMean)) fails.push(`mean ${out.mean} > ${kI * tol.swMean}`);
    // ripple: of node voltages (the outputs); a current's p-p is its edge spikes, which the reference resolves 4x finer
    if (!isI && lim(dr, tol.swRipple)) fails.push(`ripple ${out.ripple} > ${tol.swRipple}`);
    // edge times: each reference mid crossing has a live one within swEdgeSteps steps
    const mid = (sc.mn + sc.mx) / 2, sw = sc.mx - sc.mn;
    const cr = crossings(ref.t, rv, stop * WINDOW.from, mid, sw), cg = crossings(got.t, gv, stop * WINDOW.from, mid, sw);
    let worst = 0;
    for (const [A, B] of [[cr.up, cg.up], [cr.down, cg.down]]) for (const x of A) {
      if (x > stop * 0.98) continue;
      let best = Infinity; for (const y of B) best = Math.min(best, Math.abs(y - x)); worst = Math.max(worst, best);
    }
    out.edgeSteps = Number.isFinite(worst) ? +(worst / step).toFixed(2) : 'missing';
    if (!isI && lim(worst / step, tol.swEdgeSteps)) fails.push(`edge time ${out.edgeSteps} steps > ${tol.swEdgeSteps}`);
  } else {
    const pw = pointwise(); out.err = +pw.err.toFixed(5); out.at = +pw.at.toFixed(3);
    const lv = name.startsWith('I(') ? tol.smoothI : tol.smoothV;
    const dm = Math.abs(meanQ(got.t, gv) - meanQ(ref.t, rv)) / scale; out.mean = +dm.toFixed(5);
    if (lim(pw.err, lv)) fails.push(`pointwise ${out.err} > ${lv} at ${out.at} of stop`);
    if (lim(dm, tol.mean)) fails.push(`mean of last quarter ${out.mean} > ${tol.mean}`);
  }
  out.ok = fails.length === 0; out.ratio = ratio; if (fails.length) out.fails = fails;
  return out;
}

/** One JSON line per check (the tier runner's contract). */
export function check(id, ok, msg = '', ms = 0, skip = false) {
  return { id, ok: skip ? true : !!ok, skip: !!skip, ms: Math.round(ms), msg: String(msg).slice(0, 900) };
}
