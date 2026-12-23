// W3G (audit item 1.6): JS and WASM device parity driven from the WASM engine's capabilities(). Every device type the
// engine lists (and every variant it lists with its own physics) is run on a reference circuit through both live engines,
// the WASM engine (bs-engine) and the JS fallback engine (engine/js), and fails until both agree. The reference circuits
// are in tests/fixtures/parity-devices.json: by default each pin of the part is driven through its own resistor from its
// own source (levels from the pin names); a type that needs more (a supply and a load, a model, a program) has its own
// circuit there. A divergence found and not yet fixed is listed under "open" with its reason and the difference seen: it is
// printed on every run, fails when it grows, and fails when it agrees (so the list only shrinks).
// Run: node --test ui/tests/parity-devices.test.mjs (needs the WASM package: BSPICE_LIVE_PKG or ui/src/engine/wasm/pkg)
// BSPICE_PARITY_REPORT=<file> writes the per-type numbers as JSON lines.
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
const { pinNames } = await vite.ssrLoadModule('/src/editor/symbols/pins.ts');
const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
const noWasm = wasm ? false : 'no WASM package (BSPICE_LIVE_PKG or ui/src/engine/wasm/pkg)';
const REF = JSON.parse(fs.readFileSync(new URL('../../tests/fixtures/parity-devices.json', import.meta.url), 'utf8'));

/** how a pin is driven, from its name: [offset, sine amplitude, series resistance]. Supplies sit at 5 V and grounds at
 *  0 V with a small ripple through 1 Ohm (through 1 kOhm a logic part's supply sagged until it oscillated); every other pin swings 1 V to 4 V, each 37 degrees after the one before, so junctions and logic thresholds
 *  between pins are crossed both ways (a fixed level per pin left many parts off: a planted beta change went unseen). */
function level(name) {
  const n = String(name).toUpperCase().replace(/−/g, '-'); // a symbol's minus sign (v−) is a hyphen here
  if (/^(VCC[12]?|VDD[12]?|V\+|VS\+?|VIN|IN\+?|VBAT|BAT\+?|VP|PVIN|VBUS|VSUP|VM|VIO|VL|VH|VCCA|VCCB|AVDD|DVDD|VPP|EN|ON|SHDN|RUN)$/.test(n)) return [5, 0.2, 1];
  if (/^(GND[12]?|VSS[12]?|V-|VS-|AGND|DGND|PGND|VEE|0|COM|BAT-|SGND|EP)$/.test(n)) return [0, 0.2, 1];
  return [2.5, 1.5, 1000];
}

/** the default reference circuit of a type/variant: the part at the origin, pin j at [0, 6 j] on net P<j>, each net
 *  driven from its own source S<j> through its own resistor (offset, 1 kHz sine and resistance from the pin name, level()) */
function defaultCircuit(type, variant, p = {}, over = {}) {
  const names = over.pins ?? pinNames(type, variant, p);
  const parts = [], labels = [];
  const pins = names.map((_, j) => [0, 6 * j]);
  parts.push({ id: 'X1', type, ...(variant ? { variant } : {}), pins, p: structuredClone(p) });
  names.forEach((nm, j) => {
    const [lv, amp, rs] = over.levels?.[j] != null ? [over.levels[j], 0.2, 1000] : level(nm), y = 6 * j, s = [40, y], r = [20, y];
    labels.push({ name: `P${j}`, at: pins[j] });
    parts.push({ id: `R${j}`, type: 'res', pins: [pins[j], r], p: { r: over.r ?? rs } });
    parts.push({ id: `L${j}`, type: 'res', pins: [r, s], p: { r: 1e-3 } });
    parts.push({ id: `S${j}`, type: 'vsin', pins: [s, [40, y + 3]], p: { offset: lv, amp: over.amp ?? amp, freq: 1e3, phase: 37 * j } });
    parts.push({ id: `G${j}`, type: 'gnd', pins: [[40, y + 3]] });
  });
  return { bsc: 1, name: `${type}${variant ? '/' + variant : ''}`, sim: { dt: over.dt ?? 1e-6 }, parts, wires: [], labels, probes: [] };
}

function jsRun(d, stop, names) {
  const e = new JsEngine();
  const diags = e.load(structuredClone(d));
  const bad = diags.filter(x => x.severity === 'error' || x.code === 'E_MODEL');
  if (bad.length) return { err: bad.map(x => `${x.code}: ${x.message}`).join(' | ') };
  e.setDt(d.sim.dt);
  const keys = names.map(n => d.labels.find(l => l.name === n).at.join(','));
  const row = () => { const f = e.frame(); return [f.t, ...keys.map(k => f.nodeV[f.netOfPoint.get(k)])]; };
  const out = [row()];
  e.onStep = () => out.push(row());
  let guard = 0;
  while (out[out.length - 1][0] < stop && guard++ < 200) { const r = e.advance(d.sim.dt * 50, 60000); if (r.halted) return { err: `halted ${JSON.stringify(r.diags)}`, rows: out }; }
  return { rows: out };
}
function wasmRun(d, stop, names) {
  let e;
  try { e = new wasm.Engine(JSON.stringify(d)); } catch (x) { return { err: `WASM load: ${x?.message ?? x}` }; }
  try {
    e.setDt(d.sim.dt);
    const nn = e.netNames(), ix = names.map(n => nn.indexOf(n));
    if (!ix.every(k => k >= 0)) return { err: `nets ${names} not in ${nn}` };
    e.setSampler(Int32Array.from(ix), new Uint32Array(0), 1e-300);
    const f0 = e.frame(), out = [[f0.t, ...ix.map(k => f0.nodeV[k])]], w = ix.length + 1;
    let guard = 0;
    while (out[out.length - 1][0] < stop && guard++ < 200) {
      const r = e.advance(d.sim.dt * 50, 1e9);
      // a run that stops on an error is a failure, not a short run (it was compared over its first instant only)
      if (r?.stopped && r.diags?.some(x => /error/i.test(x.severity))) return { err: `halted ${JSON.stringify(r.diags.map(x => x.code + ': ' + String(x.message).slice(0, 160)))}`, rows: out };
      const n = e.sampledLen(), b = new Float64Array(n); e.takeSamples(b);
      for (let j = 0; j < n; j += w) out.push(Array.from(b.subarray(j, j + w)));
    }
    return { rows: out };
  } catch (x) { return { err: `WASM run: ${x?.message ?? x}` }; } finally { e.free(); }
}
function at(r, t, k) {
  let lo = 0, hi = r.length - 1;
  if (t <= r[0][0]) return r[0][k];
  if (t >= r[hi][0]) return r[hi][k];
  while (hi - lo > 1) { const m = (lo + hi) >> 1; if (r[m][0] <= t) lo = m; else hi = m; }
  const a = r[lo], b = r[hi];
  return b[0] === a[0] ? b[k] : a[k] + (b[k] - a[k]) * (t - a[0]) / (b[0] - a[0]);
}

/** one reference run of an entry: [worst |JS - WASM| over the compared nets and times (V), where, the op difference] */
function compare(entry) {
  const d = entry.doc ?? defaultCircuit(entry.type, entry.variant, entry.p, entry);
  const names = entry.nets ?? d.labels.map(l => l.name);
  const stop = entry.stop ?? 2e-3;
  const j = jsRun(d, stop, names), w = wasmRun(d, stop, names);
  // BSPICE_PARITY_DUMP=<dir> writes both engines' rows of each unit (for a look at a difference)
  if (process.env.BSPICE_PARITY_DUMP) fs.writeFileSync(path.join(process.env.BSPICE_PARITY_DUMP, `${d.name.replace(/\//g, '_')}.json`), JSON.stringify({ names, js: j.rows, wasm: w.rows, doc: d }));
  if (j.err || w.err) return { err: [j.err && `JS: ${j.err}`, w.err && `WASM: ${w.err}`].filter(Boolean).join(' ; ') };
  let op = 0, worst = 0, when = 0, net = '';
  names.forEach((nm, k) => { const dd = Math.abs(j.rows[0][k + 1] - w.rows[0][k + 1]); if (!(dd <= op)) op = dd; });
  const tEnd = Math.min(stop, j.rows[j.rows.length - 1][0], w.rows[w.rows.length - 1][0]);
  // compared at 200 even times (not at the step times of either engine: they step differently)
  for (let i = 0; i <= 200; i++) {
    const t = tEnd * i / 200;
    names.forEach((nm, k) => { const dd = Math.abs(at(j.rows, t, k + 1) - at(w.rows, t, k + 1)); if (!(dd <= worst)) { worst = dd; when = t; net = nm; } });
  }
  return { op, worst, when, net, tEnd };
}

const caps = wasm ? (c => (c instanceof Map ? Object.fromEntries(c) : c))(wasm.capabilities()) : {};
/** every (type, variant) the engine lists: the type itself and each listed variant */
const units = Object.entries(caps).flatMap(([t, vs]) => [[t, undefined], ...vs.map(v => [t, v])]);

test('JS and WASM agree on every device type of capabilities()', { skip: noWasm }, (tc) => {
  const report = [], fails = [];
  const out = process.env.BSPICE_PARITY_REPORT;
  if (out) fs.writeFileSync(out, '');
  // BSPICE_PARITY_SHARD=k/n runs every n-th unit from k (parallel exploratory runs); BSPICE_PARITY_ONLY=type,type/variant
  const [sk, sn] = (process.env.BSPICE_PARITY_SHARD ?? '0/1').split('/').map(Number);
  const only = process.env.BSPICE_PARITY_ONLY ? new Set(process.env.BSPICE_PARITY_ONLY.split(',')) : null;
  const mine = units.filter(([t, v], i) => i % sn === sk && (!only || only.has(t) || only.has(`${t}/${v}`)));
  const open = REF.open ?? {}, known = [];
  for (const [t, v] of mine) {
    const key = v ? `${t}/${v}` : t;
    const own = REF.devices[key];
    const entry = { type: t, variant: v, ...(REF.defaults ?? {}), ...(own ?? {}) };
    let r;
    const t0 = Date.now();
    try { r = compare(entry); } catch (x) { r = { err: `threw ${x?.stack ?? x}` }; }
    r.ms = Date.now() - t0;
    const tol = entry.tol ?? REF.tol;
    const ok = !r.err && r.op <= tol.op && r.worst <= tol.tran;
    report.push({ key, ok, ...r });
    if (out) fs.appendFileSync(out, JSON.stringify({ key, ok, ...r }) + '\n');
    const what = `${key}: ${r.err ?? `op ${r.op.toExponential(2)} V, transient ${r.worst.toExponential(2)} V at ${r.when.toExponential(3)} s on ${r.net}`}`;
    // an open divergence (REF.open: found, not yet fixed, with the reason) is reported on every run; it fails when it
    // grows past the difference recorded for it, and when it agrees (then it leaves the list)
    const o = open[key];
    if (o && ok) fails.push(`${key} agrees now: take it out of "open" in tests/fixtures/parity-devices.json`);
    else if (o && (r.err ? !o.halts : o.halts || Math.max(r.op, r.worst) > o.worst)) fails.push(`${what} (open, recorded ${o.halts ? 'a halt' : o.worst.toExponential(2) + ' V'})`);
    else if (o) known.push(what);
    else if (!ok) fails.push(what);
  }
  for (const k of known) tc.diagnostic(`open: ${k}`);
  assert.ok(units.length > 150, `capabilities() lists only ${units.length} types and variants`);
  assert.deepEqual(fails, [], `${fails.length} of ${units.length} device types and variants differ between the JS and WASM engines`);
});
