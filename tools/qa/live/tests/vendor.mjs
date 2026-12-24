// LV-VS6: every example with a vendor part (a subckt / a part with a model library): the live view names each such part
// it leaves open or approximates (a load diag with the part, E_MODEL / W_LIVE_GENERIC or another code), never silent.
// The live vs Simulate difference of these circuits is expected (Simulate runs the vendor model in ngspice): LV-ID2
// still runs them, against WASM Simulate, which takes the same stand-ins.
//
// LV-VS1 (beta D15): the live view's stand-ins of the vendor-chip examples (p.equiv on the vendor part) against the vendor
// model itself in Simulate (bspice + ngspice):
//  - bench: each two- or three-pin stand-in in a DC sweep beside its vendor model, held to the error its `how` text states
//    (TL431_G: cathode voltage within 1.5 mV from 0.5 to 27 mA, its how says 1.3 mV; SFH615A_4: CTR within 5 % from 1 to 16 mA);
//  - examples: every vendor-chip example with a stand-in, the live view (WASM, the circuit's live step) against Simulate
//    over the last quarter of the stop time, with the Balanced limits of the suite (lib.mjs TOL.balanced, the same
//    normalisation as compareSignal: the reference's range over [2 %, 100 %] of stop): the mean of each signal within
//    `mean` (2 %), the gate's switching frequency within `oscPeriod` (2 %) and its duty within `oscDuty` (4 % absolute).
//    Ripple and edge times are not compared: the stand-in is another model and the two runs drift apart cycle by cycle.
// An example whose vendor model has no honest stand-in (the averaged TI models) is checked for the message that says so.
// Simulate needs the vendor model files: BSPICE_MODELS, else local-tests.txt key bspice_models, else <bspice dir>/models;
// without them (or without bspice) LV-VS1 is skipped with the reason. The ngspice results are cached by the example text,
// the bspice binary (version and bytes, so a converter fix is a new key), the model folder and the vendor model files
// (BS_LIVE_CACHE/vs1): the flyback takes about 20 min in ngspice.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import readline from 'node:readline';
import { spawnSync } from 'node:child_process';
import { examples, readText, short, check, loadWasm, root, TMP, localPaths, runRows, docTimes, scaleOf, TOL, WINDOW } from '../lib.mjs';

const vendorParts = doc => doc.parts.filter(p => p.type === 'subckt' || (p.p && p.p.model && (p.p.lib || p.p.modelId)));

const VS_DIR = 'examples/vendor-chip-regulators';
/** The stand-in examples: the compared signals and the gate. `known` (with `closed`): a documented difference, held to a
 *  closed form instead (none at present). */
// `refStep`: Simulate's max step for the reference. The vendor oscillator's discharge ends at an ngspice switch (SW), which
// changes state for the whole step in which its control crosses: at the examples' 0.2 us the RT/CT valley comes out
// 0.03 V shallow and the frequency about 2 % high (boost: 101.44 kHz at 0.2 us, 101.79 at 50 ns, 101.71 at 25 ns, 99.38 at
// 10 ns; the bench of the oscillator with the slope network 102.94 / 101.86 / 101.52 kHz at 20 / 10 / 5 ns). The boost and
// SEPIC run at 10 ns (about 20 min each, then cached). The PFC (60 ms) runs at 0.1 us (45 min): its shortest pulse is the
// CS ramp's zero crossing, 22 ns longer at 0.2 us in a bench of its CS network (3.285 us, 3.263 us at 2.5 to 10 ns) and
// V(OUT) 425.41 V at 0.2 us, 425.23 V at 0.1 us. The flyback (18 ms, 25 min at its own step) keeps its step.
const VS1_EXAMPLES = [
  { f: `${VS_DIR}/boost-uc3843-12v-24v-current-limit.bsc`, sig: ['V(OUT)', 'V(COMP)', 'V(CS)', 'V(VREF)', 'I(L1)'], gate: 'V(GATE)', refStep: 1e-8 },
  { f: `${VS_DIR}/sepic-uc3843-12v-slope-compensation.bsc`, sig: ['V(OUT)', 'V(COMP)', 'V(CS)', 'V(VREF)', 'I(L1)', 'I(L2)'], gate: 'V(GATE)', refStep: 1e-8 },
  { f: `${VS_DIR}/offline-flyback-uc3843-230vac-12v.bsc`, sig: ['V(OUT)', 'V(COMP)', 'V(VCC)', 'V(VREF)'], gate: 'V(GATE)' },
  // the PFC runs at COMP's low clamp, where the threshold is 0 V and the AC-coupled oscillator ramp on CS sets the shortest
  // pulse (2.9 us): the vendor model holds 424 V there (F12, after the OTA's limits came into the conversion), and so must
  // the stand-in, whose latch the oscillator pulse sets once the comparator releases it, as the part's does
  // `datasheet`: a documented difference where the stand-in follows the datasheet and the vendor model does not (beta hunt
  // HK2, .claude/agent-reports/hunt080-HK-engine.md): TI SLUS223H 7.3.8, COMP pulled below two diode drops shuts the
  // output down (the reset-dominant latch keeps OUT low), and the uc384x does so since cabe28898. The bordodynov
  // UC3843.sub does not (D3 off, N011 at 0 V through 1 Mohm, its comparator trips only above 2 mV), so with COMP at its
  // 0.69 V clamp for most of the PFC run the live pulses end sooner: live V(OUT) 424.75 V before HK2 (0.74x the limit),
  // 423.35 V after, Simulate 425.23 V. That signal is held to the example's own stated agreement (its how text, FX1
  // cd3357f35: within 0.6 % of Simulate) instead of the Balanced limit; every other signal and the gate keep theirs
  { f: `${VS_DIR}/dcm-boost-pfc-uc3843-230vac-400v.bsc`, sig: ['V(OUT)', 'V(COMP)', 'V(VREF)', 'I(L1)'], gate: 'V(GATE)', refStep: 1e-7,
    datasheet: { 'V(OUT)': { rel: 0.006, why: 'HK2: the uc384x shuts down with COMP below two diode drops (TI SLUS223H 7.3.8), the vendor UC3843.sub does not' } } },
];

export function items(tier) {
  const out = [{ kind: 'vs6', files: examples().filter(f => vendorParts(JSON.parse(readText(f))).length) }];
  out.push({ kind: 'vs1-bench' });
  if (tier !== 'quick') for (const x of VS1_EXAMPLES) out.push({ kind: 'vs1', ...x, cost: 20, timeoutS: 3600 });
  out.push({ kind: 'vs1-none' });
  return out;
}

export async function run(it) {
  if (it.kind === 'vs1-bench') return vs1Bench();
  if (it.kind === 'vs1') return vs1Example(it);
  if (it.kind === 'vs1-none') return vs1None();
  const m = await loadWasm();
  const res = [];
  for (const f of it.files) {
    const json = readText(f); const doc = JSON.parse(json); const vp = vendorParts(doc);
    let e; try { e = new m.Engine(json); } catch (err) { res.push(check(`LV-VS6:${short(f)}`, true, `live refuses the circuit: ${String(err.message).slice(0, 160)}`)); continue; }
    const diags = e.diags() || []; e.free();
    const named = id => diags.filter(d => (d.parts || []).includes(id) || new RegExp(`\\b${id.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\b`).test(d.message || ''));
    const silent = vp.filter(p => !named(p.id).length);
    const said = vp.filter(p => named(p.id).length).map(p => `${p.id} ${p.p?.model ?? ''}: ${[...new Set(named(p.id).map(d => d.code))].join(',')}`);
    const open = vp.filter(p => named(p.id).some(d => d.code === 'E_MODEL')).length;
    res.push(check(`LV-VS6:${short(f)}`, !silent.length, silent.length ? `silent about ${silent.map(p => `${p.id} (${p.p?.model ?? p.type})`).join(', ')}` : `${vp.length} vendor parts named (${open} left open): ${said.join(' | ')}`));
  }
  return res;
}

// ------------------------------------------------------------------ Simulate (bspice + ngspice)

function bspiceBin() {
  if (process.env.BSPICE_BIN && fs.existsSync(process.env.BSPICE_BIN)) return process.env.BSPICE_BIN;
  const exe = process.platform === 'win32' ? 'bspice.exe' : 'bspice';
  const tdir = process.env.CARGO_TARGET_DIR || path.join(root, 'target');
  const c = ['release', 'quick'].map(p => path.join(tdir, p, exe)).filter(p => fs.existsSync(p));
  return c.sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs)[0] ?? null;
}
function modelsDir(bin) {
  if (process.env.BSPICE_MODELS) return process.env.BSPICE_MODELS;
  const l = localPaths('bspice_models')[0];
  if (l) return l;
  const d = path.join(path.dirname(bin), 'models');
  return fs.existsSync(d) ? d : null;
}
/** Why Simulate with the vendor model cannot run here ('' when it can), and the binary and model folder. */
function simulateSetup() {
  const bin = bspiceBin();
  if (!bin) return { why: 'no bspice binary (BSPICE_BIN or target/release)' };
  const models = modelsDir(bin);
  if (!models) return { why: `no vendor model folder (BSPICE_MODELS, local-tests.txt bspice_models or ${path.join(path.dirname(bin), 'models')})` };
  const ver = spawnSync(bin, ['--version'], { encoding: 'utf8', timeout: 20000, stdio: ['ignore', 'pipe', 'pipe'] }).stdout?.trim() ?? '';
  // the binary's own bytes: the model converter is compiled into it, and a fix of the conversion keeps the version
  // (the results cached before c653dc60e said 0.7.1 too and were stale)
  const binHash = crypto.createHash('sha1').update(fs.readFileSync(bin)).digest('hex');
  return { why: '', bin, models, ver, binHash };
}
/** bspice with the vendor models; returns { out, err } or throws with the reason. */
function bspice(S, args, timeoutS) {
  const dir = path.join(TMP, 'vs1'); fs.mkdirSync(dir, { recursive: true });
  const r = spawnSync(S.bin, args, { cwd: dir, encoding: 'utf8', timeout: timeoutS * 1000, maxBuffer: 1 << 26, stdio: ['ignore', 'pipe', 'pipe'],
    env: { BSPICE_PSPICE: 'off', ...process.env, BSPICE_PORT: '1', BSPICE_MODELS: S.models } });
  const text = `${r.stdout ?? ''}\n${r.stderr ?? ''}`;
  if (r.error) throw new Error(`bspice ${args[0]}: ${r.error.message}`);
  if (/was not found/.test(text)) { const e = new Error(`the vendor model file is not on this PC: ${text.match(/"message":"([^"]{0,200})/)?.[1] ?? ''}`); e.missing = true; throw e; }
  if (r.status !== 0) throw new Error(`bspice ${args[0]} exit ${r.status}: ${text.slice(-400)}`);
  return text;
}
/** Read the columns `names` (+ the first column, time or the swept value) of a bspice CSV, streaming (the PFC result is 2.9 GB). */
async function readCsv(file, names0) {
  const names = [...new Set(names0)];
  const rl = readline.createInterface({ input: fs.createReadStream(file), crlfDelay: Infinity });
  let idx = null; const t = [], s = Object.fromEntries(names.map(n => [n, []]));
  for await (const line of rl) {
    const c = line.split(',');
    if (!idx) { idx = names.map(n => c.indexOf(n)); continue; }
    t.push(+c[0]); names.forEach((n, k) => { if (idx[k] >= 0) s[n].push(+c[idx[k]]); });
  }
  for (const n of names) if (!s[n].length) delete s[n];
  return { t: Float64Array.from(t), s: Object.fromEntries(Object.entries(s).map(([k, v]) => [k, Float64Array.from(v)])) };
}
const cacheDir = () => {
  const d = process.env.BS_LIVE_CACHE || (fs.existsSync('D:/BetterSPICE-temp') ? 'D:/BetterSPICE-temp/live-cache' : path.join(TMP, 'cache'));
  const v = path.join(d, 'vs1'); fs.mkdirSync(v, { recursive: true }); return v;
};

// ------------------------------------------------------------------ metrics

/** Mean over [a, b] (trapezoid), min and max over the same window. */
function windowStats(t, v, a, b) {
  let s = 0, w = 0, mn = Infinity, mx = -Infinity;
  for (let k = 1; k < t.length; k++) {
    if (t[k] <= a || t[k - 1] >= b) continue;
    const t0 = Math.max(t[k - 1], a), t1 = Math.min(t[k], b);
    s += 0.5 * (v[k - 1] + v[k]) * (t1 - t0); w += t1 - t0;
    if (v[k] < mn) mn = v[k]; if (v[k] > mx) mx = v[k];
  }
  return { mean: w > 0 ? s / w : NaN, mn, mx };
}
/** Switching frequency and duty of a gate over [a, b]: rising crossings of the middle of its swing. */
function gateStats(t, v, a, b) {
  const { mn, mx } = windowStats(t, v, a, b); const mid = 0.5 * (mn + mx);
  const up = []; let hi = 0, tot = 0;
  for (let k = 1; k < t.length; k++) {
    if (t[k] <= a || t[k - 1] >= b) continue;
    if (v[k - 1] < mid && v[k] >= mid) up.push(t[k - 1] + (t[k] - t[k - 1]) * (mid - v[k - 1]) / (v[k] - v[k - 1]));
    const dt = Math.min(t[k], b) - Math.max(t[k - 1], a); tot += dt; if (0.5 * (v[k - 1] + v[k]) > mid) hi += dt;
  }
  return { f: up.length > 2 ? (up.length - 1) / (up[up.length - 1] - up[0]) : NaN, duty: tot > 0 ? hi / tot : NaN, n: up.length };
}
/** The reference's summary: scale (scaleOf over [2 %, 100 %]), last-quarter mean, and the gate figures. */
function summary(run, sig, gate, stop) {
  const out = { stop, sig: {} };
  for (const n of sig) {
    const v = run.s[n]; if (!v) continue;
    const from = run.t.findIndex(x => x >= WINDOW.from * stop);
    out.sig[n] = { scale: scaleOf(n, v.subarray(Math.max(0, from))).scale, ...windowStats(run.t, v, 0.75 * stop, stop) };
  }
  if (run.s[gate]) out.gate = gateStats(run.t, run.s[gate], 0.75 * stop, stop);
  return out;
}

// ------------------------------------------------------------------ the checks

async function vs1Example(it) {
  const id = `LV-VS1:${short(it.f)}`; const t0 = performance.now();
  const S = simulateSetup();
  if (S.why) return [check(id, true, `not run: ${S.why}`, 0, true)];
  const text = readText(it.f); const doc = JSON.parse(text); const T = docTimes(doc); const stop = T.stop;
  const stand = doc.parts.filter(p => p.type === 'subckt' && p.p?.equiv);
  if (!stand.length) return [check(id, false, 'the example has no stand-in (p.equiv) on its vendor parts')];
  // Simulate: cached by the example without its stand-ins (Simulate runs the vendor model whatever p.equiv says), the
  // bspice binary (its version and its bytes: the converter is in it), the model folder and the vendor model files
  const bare = structuredClone(doc); for (const p of bare.parts) if (p.p) delete p.p.equiv;
  const libs = [...new Set(doc.parts.map(p => p.p?.lib).filter(Boolean))].sort();
  const h = crypto.createHash('sha1').update(JSON.stringify(bare)).update(S.ver).update(S.binHash).update(S.models).update(it.sig.join(',') + it.gate + (it.refStep ? `@${it.refStep}` : ''));
  for (const l of libs) { const f = [path.join(S.models, 'library', 'raw', l), path.join(S.models, l)].find(x => fs.existsSync(x)); h.update(l).update(f ? fs.readFileSync(f) : 'missing'); }
  const key = h.digest('hex').slice(0, 16);
  const cf = path.join(cacheDir(), `${short(it.f).replace(/\//g, '_')}-${key}.json`);
  let ref;
  if (fs.existsSync(cf)) ref = JSON.parse(fs.readFileSync(cf, 'utf8'));
  else {
    const csv = path.join(TMP, 'vs1', `${path.basename(it.f, '.bsc')}.csv`);
    try { bspice(S, ['tran', path.join(root, it.f), ...(it.refStep ? ['--max-step', String(it.refStep)] : []), '--probes', [...new Set([...it.sig, it.gate])].join(','), '--out', csv], it.timeoutS - 120); }
    catch (e) { return [check(id, !!e.missing, `Simulate: ${e.message}`, performance.now() - t0, !!e.missing)]; }
    ref = summary(await readCsv(csv, [...it.sig, it.gate]), it.sig, it.gate, stop);
    fs.rmSync(csv, { force: true });
    fs.writeFileSync(cf, JSON.stringify(ref));
  }
  // live: the WASM engine at the circuit's live step
  const m = await loadWasm();
  const e = new m.Engine(text);
  const said = (e.diags() || []).filter(d => d.code === 'W_LIVE_GENERIC' && stand.some(p => (d.parts || []).includes(p.id)));
  e.setDt(T.dtExact);
  const lv = runRows(e, stop, [...it.sig, it.gate], { chunks: 400, wallMs: 1800000 }); e.free();
  if (lv.stopped) return [check(id, false, `live stopped: ${lv.stopped} at t = ${lv.t[lv.t.length - 1]}`, performance.now() - t0)];
  const got = summary(lv, it.sig, it.gate, stop);
  const tol = TOL.balanced; const bad = [], parts = [];
  for (const n of it.sig) {
    const a = ref.sig[n], b = got.sig[n]; if (!a || !b) { bad.push(`${n} missing (${a ? 'live' : 'Simulate'})`); continue; }
    const err = Math.abs(b.mean - a.mean) / a.scale;
    parts.push(`${n} ${b.mean.toPrecision(5)} vs ${a.mean.toPrecision(5)} (${(100 * (b.mean - a.mean) / Math.abs(a.mean || 1)).toFixed(2)} %, ${(err / tol.mean).toFixed(2)}x)`);
    const ds = it.datasheet?.[n];
    if (!(err <= tol.mean) && ds) {
      // a documented datasheet difference (VS1_EXAMPLES `datasheet`): held to its own stated bound, said in the message
      const rel = Math.abs(b.mean - a.mean) / Math.abs(a.mean);
      parts.push(`known difference on ${n}: ${ds.why}, ${(100 * rel).toFixed(2)} % (limit ${100 * ds.rel} %)`);
      if (!(rel <= ds.rel)) bad.push(`${n} mean ${b.mean.toPrecision(5)} vs ${a.mean.toPrecision(5)}: ${(100 * rel).toFixed(2)} %, over the documented ${100 * ds.rel} %`);
      continue;
    }
    if (!(err <= tol.mean)) bad.push(`${n} mean ${b.mean.toPrecision(5)} vs ${a.mean.toPrecision(5)}: ${(err / tol.mean).toFixed(2)}x the limit`);
  }
  if (ref.gate && got.gate) {
    const df = (got.gate.f - ref.gate.f) / ref.gate.f, dd = got.gate.duty - ref.gate.duty;
    parts.push(`${it.gate} ${(got.gate.f / 1e3).toFixed(2)} vs ${(ref.gate.f / 1e3).toFixed(2)} kHz (${(100 * df).toFixed(2)} %), duty ${got.gate.duty.toFixed(4)} vs ${ref.gate.duty.toFixed(4)}`);
    if (!(Math.abs(df) <= tol.oscPeriod)) bad.push(`switching frequency ${(100 * df).toFixed(2)} % (limit ${100 * tol.oscPeriod} %)`);
    if (!(Math.abs(dd) <= tol.oscDuty)) bad.push(`duty ${dd.toFixed(4)} (limit ${tol.oscDuty})`);
  }
  if (!said.length) bad.push('the live view does not say it runs a stand-in (W_LIVE_GENERIC)');
  const ms = performance.now() - t0;
  if (it.known) {
    // a documented difference: the live view is held to the closed form instead
    const cf2 = Object.entries(it.closed ?? {}).map(([n, want]) => ({ n, want, got: got.sig[n]?.mean }));
    const off = cf2.filter(c => !(Math.abs(c.got - c.want) / Math.abs(c.want) <= tol.mean));
    return [check(id, !off.length && said.length > 0, `${off.length ? 'closed form missed: ' + off.map(c => `${c.n} ${c.got} vs ${c.want}`).join(', ') + '. ' : ''}known difference (${it.known}). Live against the closed form: ${cf2.map(c => `${c.n} ${c.got?.toPrecision(5)} vs ${c.want.toPrecision(5)} (${(100 * (c.got - c.want) / c.want).toFixed(2)} %)`).join(', ')}. Live against Simulate: ${parts.join(' | ')}`, ms)];
  }
  return [check(id, !bad.length, `${bad.length ? bad.join(' | ') + ' || ' : ''}${stand.map(p => `${p.id} ${p.p.model} as ${p.p.equiv.type}`).join(', ')}, last quarter: ${parts.join(' | ')}`, ms)];
}

/** A doc of `parts` = [id, type, nets, p, variant?], every pin on its own grid point and named by a label. */
function benchDoc(name, parts) {
  const doc = { bsc: 1, name, parts: [], wires: [], labels: [], probes: [] };
  parts.forEach(([id, type, nets, p, variant], k) => {
    const pins = nets.map((n, j) => [20 * k, 10 * j]);
    nets.forEach((n, j) => { if (n === '0') doc.parts.push({ id: `G_${id}_${j}`, type: 'gnd', pins: [pins[j]] }); else doc.labels.push({ name: n, at: pins[j] }); });
    doc.parts.push({ id, type, pins, p, ...(variant ? { variant } : {}) });
  });
  return doc;
}
/** The vendor part of an example with its stand-in. */
function standIn(model) {
  const f = `${VS_DIR}/offline-flyback-uc3843-230vac-12v.bsc`;
  const p = JSON.parse(readText(f)).parts.find(q => q.p?.model === model);
  return p ? { ...p.p } : null;
}

async function vs1Bench() {
  const S = simulateSetup();
  const m = await loadWasm();
  const res = [];
  const dir = path.join(TMP, 'vs1'); fs.mkdirSync(dir, { recursive: true });
  const benches = [
    { model: 'TL431_G', nets: ['K', '0', 'REF'], extra: [['RX', 'res', ['REF', 'K'], { r: 1e-3 }]], drive: 'R1', out: 'V(K)',
      // cathode voltage within 1.5 mV (the stand-in's how text: 1.3 mV) from 0.5 to 27 mA, ref tied to the cathode
      judge: (i, dv) => (i >= 0.5e-3 && i <= 27e-3 ? Math.abs(dv) : 0), limit: 1.5e-3, unit: 'V' },
    { model: 'SFH615A_4', nets: ['A', '0', 'COL', '0'], extra: [['VC', 'vdc', ['VCC', '0'], { v: 5 }], ['RC', 'res', ['VCC', 'COL'], { r: 1e-3 }]], drive: 'R1', out: 'I(RC)', ctr: true,
      limit: 0.05, unit: 'CTR' },
  ];
  for (const b of benches) {
    const id = `LV-VS1:bench:${b.model}`; const t0 = performance.now();
    if (S.why) { res.push(check(id, true, `not run: ${S.why}`, 0, true)); continue; }
    const p = standIn(b.model);
    if (!p?.equiv) { res.push(check(id, false, `no stand-in for ${b.model} in the flyback example`)); continue; }
    const doc = benchDoc(b.model, [['V1', 'vdc', ['IN', '0'], { v: 1 }], ['R1', 'res', ['IN', b.ctr ? 'A' : 'K'], { r: b.ctr ? 100 : 1000 }], ['U', 'subckt', b.nets, p], ...b.extra]);
    const file = path.join(dir, `bench-${b.model}.bsc`); fs.writeFileSync(file, JSON.stringify(doc));
    const csv = path.join(dir, `bench-${b.model}.csv`);
    const [lo, hi, st] = b.ctr ? [0, 3, 0.02] : [0, 30, 0.1];
    try { bspice(S, ['dc', file, '--source', 'V1', '--start', String(lo), '--stop', String(hi), '--step', String(st), '--out', csv], 300); }
    catch (e) { res.push(check(id, !!e.missing, `Simulate: ${e.message}`, performance.now() - t0, !!e.missing)); continue; }
    const ref = await readCsv(csv, ['I(R1)', b.out, 'V(K)']);
    let sw; try { sw = m.dcSweep(JSON.stringify(doc), 'V1', lo, hi, st); } catch (e) { res.push(check(id, false, `live dc sweep refused: ${e.diags?.[0]?.message ?? e}`)); continue; }
    const col = n => sw.series.find(x => x.name === n)?.values;
    const li = col('I(R1)'), lo2 = col(b.out);
    let worst = 0, at = 0;
    for (let k = 0; k < ref.t.length && k < li.length; k++) {
      const iref = ref.s['I(R1)'][k];
      if (b.ctr) {
        if (iref < 1e-3 || iref > 16e-3) continue;
        // CTR at the same LED current: the live LED drops another voltage, so compare against the live run interpolated at iref
        let j = 1; while (j < li.length - 1 && li[j] < iref) j++;
        const w = (iref - li[j - 1]) / ((li[j] - li[j - 1]) || 1), ilive = lo2[j - 1] + (lo2[j] - lo2[j - 1]) * w;
        const e = Math.abs(ilive / ref.s[b.out][k] - 1); if (e > worst) { worst = e; at = iref; }
      } else {
        const e = b.judge(iref, lo2[k] - ref.s[b.out][k]); if (e > worst) { worst = e; at = iref; }
      }
    }
    const ok = worst <= b.limit;
    res.push(check(id, ok, `${b.model} as ${p.equiv.type}${p.equiv.variant ? ' ' + p.equiv.variant : ''}: worst ${b.ctr ? (100 * worst).toFixed(2) + ' % of the CTR' : (1e3 * worst).toFixed(3) + ' mV'} at ${(1e3 * at).toFixed(2)} mA (limit ${b.ctr ? 100 * b.limit + ' %' : 1e3 * b.limit + ' mV'})`, performance.now() - t0));
  }
  return res;
}

/** The vendor-chip examples without a stand-in say why (E_MODEL "... is accurate-only", the approved short text of b801b2178), naming the part. */
async function vs1None() {
  const m = await loadWasm();
  const res = [];
  for (const f of examples().filter(x => x.startsWith(VS_DIR))) {
    const text = readText(f); const doc = JSON.parse(text);
    const open = doc.parts.filter(p => p.type === 'subckt' && !p.p?.equiv);
    if (!open.length) continue;
    const e = new m.Engine(text); const d = e.diags() || []; e.free();
    const miss = open.filter(p => !d.some(x => x.code === 'E_MODEL' && (x.parts || []).includes(p.id) && /is accurate-only/.test(x.message)));
    res.push(check(`LV-VS1:none:${short(f)}`, !miss.length, miss.length ? `no message saying why ${miss.map(p => p.id).join(', ')} has no stand-in` : `${open.map(p => `${p.id} ${p.p.model}`).join(', ')}: no honest stand-in (an averaged regulator model), E_MODEL says so and Simulate runs it`));
  }
  return res;
}
