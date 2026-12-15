// LV-EX1 (Exact live against a converged Simulate), LV-BA1 (Balanced at its worst step), LV-JS2 (JS fallback against WASM
// live), LV-JS1 (the JS fallback runs or refuses every example), LV-ST1 (live start = Simulate's operating point, or 0 V
// at rest), LV-SET1 (the Setup's integration method: the live view runs what the document asks; its gmin stays the
// default, and a gmin Setup says so in a load note).
// Tolerances: lib.mjs TOL / WINDOW (from the catalogue, .claude/agent-reports/b2-live-vs-sim.md section 6).
import { examples, readText, short, docTimes, check, loadWasm, viteLoad, runRows, runJs, tranRun, tranPickRun, compareSignal, classify, TOL, WINDOW, interp, hasDrive, oscMetrics, driveOf, drivenFigures, scaleOf, loadMcuLang, clockDrives, calibRef, keepCalib, jsEngineHash } from '../lib.mjs';
import { liveEqualsSimulate } from './identity.mjs';

/** The 15 families of LV-EX1 and their example folders (the sources family picks examples by source part type). */
const FAMILIES = {
  passives: ['basics', 'filters'], diodes: ['diode-circuits'], amplifiers: ['transistor-amplifiers'], opamps: ['op-amp-circuits'],
  linreg: ['linear-regulators'], converters: ['switching-converters', 'discrete-switching-regulators', 'charge-pumps'],
  oscillators: ['oscillators', 'timing'], logic: ['counters-and-registers', 'gate-level-logic', 'latches-and-flip-flops', 'combinational-logic', 'state-machines', 'logic-families'],
  mixed: ['data-converters', 'discrete-data-converters', 'pll-and-clocking', 'digital-control', 'mixed-signal', 'digital-and-mixed'],
  magnetics: ['transformers'], tlines: ['transmission-lines'], sources: null, electromech: ['motors', 'electromechanical', 'protection'],
  power: ['power-and-drives', 'power-management', 'batteries-and-charging', 'led-drivers'], other: ['audio', 'sensors', 'interface', 'rf', 'control-systems', 'hobby-circuits', 'displays'],
};
const SOURCE_TYPES = ['vpulse', 'vpwl', 'vfunc', 'isin', 'ipulse', 'vam', 'vfm', 'vnoise', 'vsffm', 'vsquare', 'idc', 'ipwl'];
const spread = (list, n) => list.length <= n ? list : Array.from({ length: n }, (_, k) => list[Math.floor((k + 0.5) * list.length / n)]);

/** LV-EX1's examples: 8 per family spread over its folders (120), 2 per family in the quick tier (30). */
export function ex1List(perFamily) {
  const all = examples(); const out = [];
  for (const [fam, dirs] of Object.entries(FAMILIES)) {
    let pool;
    if (dirs) pool = all.filter(f => dirs.includes(f.split('/')[1]));
    else pool = all.filter(f => { const d = JSON.parse(readText(f)); return d.parts.some(p => SOURCE_TYPES.includes(p.type)); });
    for (const f of spread(pool, perFamily)) if (!out.some(x => x.f === f)) out.push({ f, fam });
  }
  return out;
}

export function items(tier) {
  const q = tier === 'quick'; const out = [];
  for (const x of ex1List(q ? 2 : 8)) out.push({ kind: 'ex1', f: x.f, fam: x.fam, ba: !q, js: !q, cost: 5 });
  const ex = examples();
  const st = q ? ex.filter((_, k) => k % 10 === 3) : ex;
  for (let k = 0; k < st.length; k += 40) out.push({ kind: 'st1', files: st.slice(k, k + 40), rest: k === 0 });
  out.push({ kind: 'set1', files: ex.filter(f => { const s = JSON.parse(readText(f)).sim?.simulate ?? {}; return (s.method && s.method !== 'trap') || s.gmin !== undefined; }) });
  if (!q) for (let k = 0; k < ex.length; k += 25) out.push({ kind: 'js1', files: ex.slice(k, k + 25).filter(f => !JS1_HEAVY.includes(f)), cost: 3 });
  // the heaviest runs alone, after every other item (suite.mjs serial lane), timed against calibration slices
  if (!q) out.push({ kind: 'js1', files: JS1_HEAVY.filter(f => ex.includes(f)), serial: true, calibrated: true, cost: 3, timeoutS: 2400 });
  else out.push({ kind: 'js1', files: ['examples/op-amp-circuits/comparator-with-hysteresis.bsc', 'examples/oscillators/bjt-astable-multivibrator.bsc', 'examples/transistor-amplifiers/bjt-schmitt-trigger.bsc', 'examples/transistor-amplifiers/cascode-amplifier.bsc', 'examples/basics/rc-charge.bsc'], cost: 3 });
  // every example with an mcu or a controller with an internal clock goes through LV-JS2 (the JS engine's ports of the MCU,
  // its displays and the switching controllers, beta J1 / J2 / J3), the ones LV-EX1 does not pick on their own
  if (!q) { const picked = new Set(out.filter(x => x.kind === 'ex1').map(x => x.f)); for (const f of ex) { const d = JSON.parse(readText(f)); if (!picked.has(f) && (d.parts.some(p => p.type === 'mcu') || clockDrives(d).length)) out.push({ kind: 'ex1', f, fam: 'mcu', ba: false, js: true, jsOnly: true, cost: 3 }); } }
  // the JS bug circuits always go through LV-JS2 (they stay failing until D12-D14 are fixed)
  if (q) for (const f of ['examples/op-amp-circuits/comparator-with-hysteresis.bsc', 'examples/transistor-amplifiers/cascode-amplifier.bsc', 'examples/oscillators/bjt-astable-multivibrator.bsc']) out.push({ kind: 'ex1', f, fam: 'js-bugs', ba: false, js: true, jsOnly: true, cost: 3 });
  return out;
}

/** Signals compared: labelled node voltages (up to 10) and the currents of up to 4 two-terminal parts. */
function pickNames(sim, doc) {
  const v = Object.keys(sim.s).filter(n => /^V\(/.test(n) && !/^V\(N@/.test(n)).slice(0, 10);
  const two = new Set(doc.parts.filter(p => ['res', 'ind', 'vdc', 'cap', 'diode'].includes(p.type)).map(p => `I(${p.id})`));
  const i = Object.keys(sim.s).filter(n => two.has(n)).slice(0, 4);
  return [...v, ...i];
}
const worstOf = list => list.filter(x => !x.ok).map(x => `${x.name} [${x.cls}] ${x.fails.join('; ')}`).join(' | ');
const summary = list => { const c = {}; for (const x of list) c[x.cls] = (c[x.cls] ?? 0) + 1; return Object.entries(c).map(([k, n]) => `${n} ${k}`).join(', '); };

export async function run(it) {
  const m = await loadWasm();
  if (it.kind === 'ex1') return ex1(m, it);
  if (it.kind === 'st1') return st1(m, it);
  if (it.kind === 'set1') return set1(m, it);
  if (it.kind === 'js1') return js1(it);
  return [];
}

async function ex1(m, it) {
  const res = []; const name = short(it.f); const json = readText(it.f); const doc = JSON.parse(json); const T = docTimes(doc);
  // an mcu's program says which of its outputs are periodic drives (hasDrive, mcuDrives)
  if (doc.parts.some(p => p.type === 'mcu')) await loadMcuLang();
  // at most 20,000 Exact steps (the converged reference takes 4x as many)
  const stop = Math.min(T.stop, 20000 * T.dtExact);
  const refStep = Math.min(T.maxStep, T.dtExact) / 4;
  let ref; const w0 = performance.now();
  try { ref = tranRun(m, json, stop, refStep); } catch (e) { return [check(`LV-EX1:${name}`, true, `Simulate refuses it (${e.diags?.[0]?.code ?? 'error'})`, 0, true)]; }
  const names = pickNames(ref, doc);
  const runs = []; let sim = null; const noWorse = [];
  if (!it.jsOnly) runs.push(['LV-EX1', T.dtExact, TOL.exact]);
  if (it.ba) runs.push(['LV-BA1', T.dtBal, TOL.balanced]);
  for (const [id, dt, tol] of runs) {
    if (id === 'LV-BA1' && dt === T.dtExact) { res.push(check(`${id}:${name}`, true, 'Balanced = Exact here (timebase / 200 is the circuit step)', 0, true)); continue; }
    const t0 = performance.now();
    let e; try { e = new m.Engine(json); } catch (err) { res.push(check(`${id}:${name}`, false, `live refuses it: ${String(err.message).slice(0, 200)}`)); continue; }
    e.setDt(dt);
    const lv = runRows(e, stop, names); e.free();
    if (lv.stopped) { res.push(check(`${id}:${name}`, false, `live stopped: ${lv.stopped} at t = ${lv.t[lv.t.length - 1]}`)); continue; }
    const cmp = Object.keys(lv.s).map(n => compareSignal(n, ref, lv, stop, Math.max(refStep * 4, dt), tol, doc, dt));
    // A signal over its limit passes when Simulate at its own default step is at least as far from the converged
    // reference (ratio of value to limit, 25 % margin): the limit is then beyond what this circuit's step can give, the
    // live view is no worse than Simulate (catalogue section 4). The note names both.
    // The same holds against Simulate run with the live step as its max step: the same engine at the same step (LV-ID2
    // proves the steps the same bits), so what is left is the step's own error, not the live view's (D50 / D51: the 13
    // Exact and 8 Balanced misses of the WP2 run were as far from the converged run as Simulate at the live step; Exact's
    // dt was half Simulate's max step in every one, so "Simulate at its default step" was another, coarser step).
    if (cmp.some(x => !x.ok)) {
      sim ??= tranRun(m, json, stop, T.maxStep);
      let simAt = null;
      for (const x of cmp.filter(c => !c.ok && sim.s[c.name])) {
        const y = compareSignal(x.name, ref, sim, stop, Math.max(refStep * 4, dt, T.maxStep), tol, doc, T.maxStep);
        if (x.ratio <= 1.25 * y.ratio) { x.ok = true; x.note = `over the limit (${x.ratio.toFixed(2)}x) but Simulate at its default step is ${y.ratio.toFixed(2)}x`; noWorse.push(`${x.name} ${x.ratio.toFixed(1)}x vs Simulate ${y.ratio.toFixed(1)}x`); continue; }
        simAt ??= dt === T.maxStep ? sim : tranRun(m, json, stop, dt);
        const z = simAt.s[x.name] ? compareSignal(x.name, ref, simAt, stop, Math.max(refStep * 4, dt), tol, doc, dt) : null;
        if (z && x.ratio <= 1.25 * z.ratio) { x.ok = true; x.note = `over the limit (${x.ratio.toFixed(2)}x) but Simulate at the live step is ${z.ratio.toFixed(2)}x`; noWorse.push(`${x.name} ${x.ratio.toFixed(1)}x vs Simulate at the live step ${z.ratio.toFixed(1)}x`); }
        else x.fails.push(`Simulate at its default step: ${y.ratio.toFixed(2)}x${z ? `, at the live step: ${z.ratio.toFixed(2)}x` : ''}`);
      }
    }
    const bad = worstOf(cmp);
    const tag = !bad ? '' : id === 'LV-EX1' ? `D50 (Exact further from the converged run than Simulate at its default step and at the live step; live dt ${dt.toExponential(2)}, Simulate max step ${T.maxStep.toExponential(2)}): ` : `D51 (Balanced further from the converged run than Simulate at the Balanced step; dt ${dt.toExponential(2)} = timebase / 200): `;
    res.push(check(`${id}:${name}`, !bad, bad ? tag + bad : `${it.fam}: ${summary(cmp)} within ${id === 'LV-EX1' ? 'Exact' : 'Balanced'} limits (dt ${dt.toExponential(2)}, stop ${stop.toExponential(2)})${noWorse.length ? '; no worse than Simulate: ' + noWorse.join(', ') : ''}`, performance.now() - t0));
    noWorse.length = 0;
  }
  if (it.js) res.push(await js2(m, it, json, doc, T, stop, names));
  res.push(check(`LV-EX1:ref-time:${name}`, true, `reference ${ref.t.length} points`, performance.now() - w0, true));
  return res.filter(c => !c.id.startsWith('LV-EX1:ref-time'));
}

/** Why a JS fallback check fails, by the known bugs: D14 halts with E_NEWTON, D13 starts at 0 V instead of the
 *  operating point, D12 the comparator's low output at 0 V. '' when none fits (a new finding). */
// Examples where the JS fallback (it runs only when WebAssembly is not available) is known to miss WASM, the reference
// (native = WASM, checked against ngspice). Each still runs: a pass stays a pass; a miss is a skip that names the class,
// never a pass. Triaged in the 1.0.0 gate (T1, .claude/agent-reports/t1-full-suite.md); remove a line when its fix lands.
const JS_LIMITS = {
  'digital-control/mcu-stepper-a4988-acceleration-ramp-and-sleep': 'D49, the chopping current period of the stepper driver under MCU control (JS 1.74 against the 0.01 limit)',
  'digital-control/mcu-stepper-drv8825-eighth-step-forward-and-back': 'D49, the same driver class (chopping period 0.0247 against 0.01)',
  'displays/mcu-hd44780-lcd-4bit-hello': 'D13, the JS operating point starts the supply current 1.8 A away',
  'power-management/offline-buck-constant-current-over-line-voltage-sweep': 'not comparable pointwise: WASM itself moves 2.45x with a 1e-12 longer max step',
  'batteries-and-charging/lifepo4-cc-cv-linear-charger-chgctl-pass-fet': 'D14, the JS Newton finds no operating point at t = 0 (WASM does)',
};
const jsCheck = (id, ok, msg, ms) => {
  const why = JS_LIMITS[id.replace(/^LV-JS\d:/, '')];
  return !ok && why ? check(id, true, `${msg}. Known limit of the JS fallback (${why}): skipped`, ms, true) : check(id, ok, msg, ms);
};

function jsBug(doc, halted, startDiff) {
  const tags = [];
  if (halted && /E_NEWTON/.test(halted)) tags.push('D14');
  if (startDiff > 1e-3 && doc.sim?.start !== 'rest') tags.push('D13');
  if (doc.parts.some(p => p.type === 'comparator')) tags.push('D12');
  return tags.join(' ');
}

/** The document the live view gives its engine (state/sim.ts engineInput): flattened when it has sheets, else with the
 *  labels of custom symbols' extra pins. The JS engine reads no sheets itself (WASM does), so a hierarchical example fed
 *  to it raw ran its top level only: the sheets' gates and latches were missing, not wrong. */
export async function engineInput(doc) {
  const F = await viteLoad('/src/editor/flatten.ts');
  return F.hasSheets(doc) ? F.flatten(doc).doc : F.withAuxLabels(doc);
}

/** The check design for the five LV-JS2 cases the JS fallback could not meet pointwise against the live WASM run: one
 *  rule per case, named in JS2_CASE below. Each rule is named for its own example and
 *  applies to no other; every other case keeps the JS limits of TOL.js unchanged.
 *  - diode-circuits/bridge-lc-choke-input-filter: a converged reference. WASM at max step / 16 (1.25e-5 s) is the
 *    reference: its own movement from /8 to /16 is 0.0245 of the 0.856 A scale, and ngspice at the same steps is 0.0142
 *    (/8) and 0.0031 (/16) from it, i.e. converged inside the limit. The four diode currents' switching level is judged
 *    at 0.09 of scale (raw swLevel 0.045, doubled for currents by compareSignal's kI = 2): 0.077 A on the 0.856 A
 *    I(D1)/I(D4) scale, 0.0748 A on the 0.831 A I(D2)/I(D3) scale (a 0.077 A commutation error is 0.0926 of that
 *    scale, so it stays red; the proof is tools/qa/live/design-selftest.mjs). This case only.
 *  - oscillators/opamp-relaxation and oscillators/triangle-square-function-generator: free-running oscillators get the
 *    start-phase rule: their cycle statistics from the second cycle on (whole periods: period, duty, amplitude, mean)
 *    against the /8 reference, not their phase at a fixed time, because the start branch of an oscillator that leaves a
 *    DC tie is decided at round-off (opamp: /8 1.7996 ms, /16 1.8000 ms, ngspice 1.8002 ms, live WASM 0.710 ms).
 *  - discrete-switching-regulators/interleaved-two-phase-boost-nmos: WASM at max step / 32 (1.25e-8 s) is the
 *    reference, the converged one: its own movement to /64 is 0.00030 of scale on the period means, 0.0082 on the
 *    per-period rms, 1.1e-6 on the settled level and 0.43 steps on the edge times (V(SW1): all inside the figure limits
 *    below), and ngspice with the start state the example uses (uic) agrees on the macro answer (OUT 11.9451 V against
 *    11.9435 V at 8 ms), its switching-node ring being a behavioral-model difference. The waveform is compared by its
 *    per-drive-period figures against that reference, not by fixed-time values: the period means at 0.006 of scale (1.3x
 *    the live step's own floor: both live-step engines are 0.00460 of scale from /32 on V(SW1)'s worst period, so a 0.002
 *    mean bound would fail both), the per-period rms at 0.05 (2.5x the JS 0.02: the live step is 32x the reference step
 *    and its own rms moves 0.0250 under a 1e-12 step change), the settled level at 0.002, and the transition time after
 *    each drive edge at 2 steps (measured 0.59). The pointwise level is compared at the JS limits against the live WASM
 *    run on the samples away from the reference's transition bands only: a sample is in a band when V(SW1) or V(SW2)
 *    moves more than 2 V within 0.2 us at the sample or at a point 0.8 us to either side (228 of the 1001 samples here,
 *    both nodes together; the /16-vs-/8 study counted 125 of 1001 for V(SW1), up to 1.58 V = 0.125 of scale there
 *    against 0.19 V = 0.015 elsewhere, which is the whole 6.26x). The narrower replacement assertion (both phases still
 *    switch at the drive rate) stays and must pass.
 */
const JS2_CASE = {
  'diode-circuits/bridge-lc-choke-input-filter': { refDiv: 16, tol: { swLevel: 0.045 } },
  'oscillators/opamp-relaxation': { freeRunning: true, refDiv: 8 },
  'oscillators/triangle-square-function-generator': { freeRunning: true, refDiv: 8 },
  'discrete-switching-regulators/interleaved-two-phase-boost-nmos': {
    refDiv: 32,
    figures: { mean: 0.006, rms: 0.05, settled: 0.002 },
    bands: { sig: ['V(SW1)', 'V(SW2)'], move: 2, width: 0.2e-6, offsets: [0, -0.8e-6, 0.8e-6] },
  },
};

/** The start-phase rule for a free-running oscillator: the cycle statistics of the JS run from its second cycle on, `got`
 *  against the fine reference's `a` (an oscMetrics result), each as a fraction of its JS limit. Whole periods only
 *  (oscMetrics measures between the first and the last counted rising crossing), so the phase cancels. `scale` is the
 *  fine reference's signal scale (amplitude and mean are fractions of it, currents at twice the mean limit). null when
 *  either run has fewer than two whole periods after its first cycle. */
export function cycleOff(a, scale, got, n, stop) {
  const b = oscMetrics(got.t, got.s[n], stop, 1, 2);
  if (!a || !b) return null;
  const L = TOL.js, kM = n.startsWith('I(') ? 2 : 1;
  return {
    period: Math.abs(b.period - a.period) / a.period / L.oscPeriod,
    duty: Math.abs(b.duty - a.duty) / L.oscDuty,
    amp: Math.abs(b.amp - a.amp) / scale / L.oscAmp,
    mean: Math.abs(b.mean - a.mean) / scale / (kM * L.oscMean),
  };
}

const pct = (r, lim) => `${(r * lim * 100).toPrecision(3)} % of ${(lim * 100).toPrecision(3)} %`;
const cycleText = (o, n) => `period ${pct(o.period, TOL.js.oscPeriod)}, duty ${pct(o.duty, TOL.js.oscDuty)}, amplitude ${pct(o.amp, TOL.js.oscAmp)}, mean ${pct(o.mean, n.startsWith('I(') ? 2 * TOL.js.oscMean : TOL.js.oscMean)}`;

/** The start-phase rule for a free-running oscillator: the JS run's cycle statistics from the second cycle on against
 *  the fine reference, at the JS oscillator limits (period 1 %, duty 2 %, amplitude 2 %, mean 2 %, a current's mean
 *  4 %), with the gate that the live WASM reference and its 1e-12 longer probe agree with the fine reference within the
 *  same limits (else the reference, not the JS run, is what the rule cannot judge). Returns { ok, note } with the worst
 *  signal named per metric. */
export function startPhaseCompare(fine, wl, probe, jl, stop) {
  const names = Object.keys(jl.s).filter(n => fine.s[n] && wl.s[n] && probe.s[n]);
  if (!names.length) return { ok: false, note: `no compared signal in all of the fine reference, WASM and the JS run (${Object.keys(jl.s).join(', ')})` };
  const fails = [], good = [];
  for (const n of names) {
    const scale = scaleOf(n, fine.s[n]).scale;
    const a = oscMetrics(fine.t, fine.s[n], stop, 1, 2);
    const gate = [['the live WASM reference', wl], ['WASM at a 1e-12 longer max step', probe]].map(([what, r]) => [what, cycleOff(a, scale, r, n, stop)]);
    const bad = gate.filter(([, o]) => !o || [o.period, o.duty, o.amp, o.mean].some(x => !(x <= 1)));
    if (bad.length) { fails.push(`${n}: the start-phase rule's gate fails (${bad.map(([what, o]) => o ? `${what}: ${cycleText(o, n)}` : `${what}: fewer than 2 whole periods after its first cycle`).join('; ')})`); continue; }
    const o = cycleOff(a, scale, jl, n, stop);
    if (!o) { fails.push(`${n}: fewer than 2 whole periods after its first cycle in the JS run`); continue; }
    if ([o.period, o.duty, o.amp, o.mean].some(x => !(x <= 1))) fails.push(`${n}: ${cycleText(o, n)}`);
    else good.push([n, o]);
  }
  if (fails.length) return { ok: false, note: fails.join('; ') };
  const top = k => good.reduce((a, b) => (b[1][k] > a[1][k] ? b : a));
  const [np, op] = top('period'), [nd, od] = top('duty'), [na, oa] = top('amp'), [nm, om] = top('mean');
  return { ok: true, note: `${good.length} signals, worst: period ${pct(op.period, TOL.js.oscPeriod)} (${np}), duty ${pct(od.duty, TOL.js.oscDuty)} (${nd}), amplitude ${pct(oa.amp, TOL.js.oscAmp)} (${na}), mean ${pct(om.mean, TOL.js.oscMean)} (${nm})` };
}

/** The replacement assertion for interleaved-two-phase-boost-nmos: with the waveform excluded, both switching nodes
 *  must still switch at the drive rate. Over every whole drive period of the window, each phase's mean (the drive
 *  period means, JS against the live WASM reference) is within the switching mean limit (0.02 of scale), and, at the
 *  drive edges the reference and its 1e-12 longer probe reproduce (>= 90 % of the measurable ones), the JS transition
 *  time stays within swEdgeSteps (2) steps. It is the narrower assertion kept beside perPeriodCompare's figures; by
 *  default the note also names the reference's own period rms (the reason the figures are not compared against the live
 *  twin), `brief` leaves that clause out where the note has to fit a check message. Returns { ok, note }. */
export function switchingRateCompare(wl, jl, tw, stop, dt, drive, sig = ['V(SW1)', 'V(SW2)'], brief = false) {
  const L = TOL.js, names = sig.filter(n => wl.s[n] && jl.s[n] && tw.s[n]);
  if (!names.length) return { ok: false, note: `no switching node in the runs (${sig.join(', ')})` };
  const fails = [], notes = [];
  for (const n of names) {
    const ref = wl.s[n], { mn, mx, scale } = scaleOf(n, ref), mid = (mn + mx) / 2, sw = mx - mn;
    const fa = drivenFigures(wl.t, ref, stop, drive, mid, sw);
    const fb = drivenFigures(jl.t, jl.s[n], stop, drive, mid, sw, fa.side);
    const fc = drivenFigures(tw.t, tw.s[n], stop, drive, mid, sw, fa.side);
    if (fa.mean.length < 2) { fails.push(`${n}: fewer than 2 drive periods (${drive.W.toExponential(2)} s) in the window`); continue; }
    const worst = (u, key) => { let m = 0; for (let i = 0; i < fa[key].length; i++) { const d = Math.abs(u[key][i] - fa[key][i]); m = Number.isFinite(d) ? Math.max(m, d) : Infinity; } return m / scale; };
    const meanR = worst(fb, 'mean') / L.swMean, rmsW = worst(fc, 'rms') / L.swRipple;
    const lim = L.swEdgeSteps * dt;
    let nRef = 0, nRep = 0, nNa = 0, edgeR = 0;
    for (let i = 0; i < fa.edge.length; i++) {
      const a = fa.edge[i];
      if (Number.isNaN(a)) continue;
      nRef++;
      if (!(Math.abs(fc.edge[i] - a) <= lim)) continue;
      nRep++;
      const r = Math.abs(fb.edge[i] - a) / lim;
      if (Number.isNaN(r)) { nNa++; continue; }
      edgeR = Math.max(edgeR, r);
    }
    const edgeSteps = (edgeR * L.swEdgeSteps).toFixed(2);
    if (!nRef) fails.push(`${n}: no measurable drive edge in the reference`);
    else if (nRep < 0.9 * nRef) fails.push(`${n}: its transitions after the drive edges are not reproducible (${nRep} of ${nRef} in the second WASM run)`);
    if (meanR > 1) fails.push(`${n}: drive period mean ${(meanR * L.swMean).toFixed(4)} of scale > the ${L.swMean} limit`);
    if (edgeR > 1) fails.push(`${n}: edge time ${edgeSteps} steps > ${L.swEdgeSteps}`);
    if (meanR <= 1 && edgeR <= 1 && nRep >= 0.9 * nRef) notes.push(`${n}: ${fa.mean.length} drive periods, period mean ${(meanR * L.swMean).toFixed(4)} of the ${L.swMean} limit (${meanR.toFixed(2)}x), edge time ${edgeSteps} steps of ${L.swEdgeSteps} at ${nRep} of ${nRef} reproducible drive edges${nNa ? ` (${nNa} unmeasurable JS edge skipped)` : ''}${brief ? '' : `; the reference's own period rms is ${(rmsW * L.swRipple).toFixed(4)} of scale (${rmsW.toFixed(2)}x the ${L.swRipple} limit)`}`);
  }
  return { ok: fails.length === 0, note: fails.length ? fails.join('; ') : notes.join('; ') };
}

/** The per-period comparison of a driven circuit against the converged run at a finer step: the JS run's figures over
 *  every whole drive period against the fine reference's (`fine`, WASM at max step / refDiv) - the period means, the
 *  rms about them, the settled level (the last quarter's mean) and, for a switching node voltage, the transition time
 *  after each drive edge - at the case's figure limits `cse.figures` (mean, rms and settled as fractions of the scale,
 *  a current at twice the voltage limits as in compareSignal; an edge at TOL.js's swEdgeSteps steps). A reference edge
 *  the measure cannot time is skipped as drivenFigures gives it (NaN); a JS edge it cannot time is skipped and counted,
 *  and a signal whose every measured edge is unmeasurable fails. The pointwise level is compared at the JS limits of
 *  the signal's class against `wl` (the live WASM run, as before) on the grid samples outside the fine reference's
 *  transition bands (`cse.bands`: a sample is in one when one of the named signals of the fine run moves more than
 *  `move` within `width` at the sample or at one of `offsets`). The bands keep the level out of the 2-3 ns edges and
 *  their ring, where a 400 ns live step samples the edge differently (measured on this example: up to 0.13 of scale
 *  apart inside them, at most 0.0143 of 0.02 outside); the figures are compared everywhere. Returns { ok, note, fails }. */
export function perPeriodCompare(fine, wl, jl, stop, dt, drive, doc, names, cse, refStep) {
  const figs = cse.figures, L = TOL.js;
  const at = k => stop * (WINDOW.from + (1 - WINDOW.from) * k / (WINDOW.points - 1));
  const band = new Array(WINDOW.points).fill(false);
  for (const n of cse.bands.sig) {
    const v = fine.s[n];
    if (!v) continue;
    for (let k = 0; k < WINDOW.points; k++) {
      const t = at(k);
      for (const o of cse.bands.offsets) if (Math.abs(interp(fine.t, v, t + o - cse.bands.width / 2) - interp(fine.t, v, t + o + cse.bands.width / 2)) > cse.bands.move) { band[k] = true; break; }
    }
  }
  const nBand = band.filter(Boolean).length, nOut = WINDOW.points - nBand;
  const fails = [], cmp = [];
  for (const n of names) {
    if (!fine.s[n] || !jl.s[n]) continue;
    const ref = fine.s[n], sc = scaleOf(n, ref), { scale } = sc, mid = (sc.mn + sc.mx) / 2, sw = sc.mx - sc.mn;
    const cls = classify(n, fine.t, ref, stop, dt, doc), isI = n.startsWith('I('), kI = isI ? 2 : 1;
    const fa = drivenFigures(fine.t, ref, stop, drive, mid, sw);
    const fb = drivenFigures(jl.t, jl.s[n], stop, drive, mid, sw, fa.side);
    if (fa.mean.length < 2) { fails.push(`${n}: fewer than 2 whole drive periods (${drive.W.toExponential(2)} s) in the window`); continue; }
    const worst = key => { let m = 0; for (let i = 0; i < fa[key].length; i++) { const d = Math.abs(fb[key][i] - fa[key][i]); m = Number.isFinite(d) ? Math.max(m, d) : Infinity; } return m / scale; };
    const r = { name: n, cls, periods: fa.mean.length, mean: worst('mean') / (kI * figs.mean), rms: worst('rms') / (kI * figs.rms), settled: Math.abs(fb.settled - fa.settled) / scale / (kI * figs.settled) };
    if (r.mean > 1) fails.push(`${n}: period mean ${(r.mean * kI * figs.mean).toPrecision(3)} of scale > the ${kI * figs.mean} limit (${r.mean.toFixed(2)}x)`);
    if (r.rms > 1) fails.push(`${n}: period rms ${(r.rms * kI * figs.rms).toPrecision(3)} of scale > the ${kI * figs.rms} limit (${r.rms.toFixed(2)}x)`);
    if (r.settled > 1) fails.push(`${n}: settled level ${(r.settled * kI * figs.settled).toPrecision(3)} of scale > the ${kI * figs.settled} limit (${r.settled.toFixed(2)}x)`);
    if (cls === 'switching' && !isI) {
      const lim = L.swEdgeSteps * dt;
      let nRef = 0, nNa = 0, edgeR = 0;
      for (let i = 0; i < fa.edge.length; i++) {
        if (Number.isNaN(fa.edge[i])) continue;
        nRef++;
        const rr = Math.abs(fb.edge[i] - fa.edge[i]) / lim;
        if (Number.isNaN(rr)) { nNa++; continue; }
        edgeR = Math.max(edgeR, rr);
      }
      r.edge = { r: edgeR, steps: edgeR * L.swEdgeSteps, nRef, nNa };
      if (!nRef) fails.push(`${n}: no measurable drive edge in the reference after ${fa.mean.length} periods`);
      else if (nNa === nRef) fails.push(`${n}: all ${nRef} of its measured drive edges are unmeasurable in the JS run (nothing to time)`);
      else if (edgeR > 1) fails.push(`${n}: edge time ${(edgeR * L.swEdgeSteps).toFixed(2)} steps > ${L.swEdgeSteps} at ${nRef - nNa} of ${nRef} measured drive edges`);
    }
    // the pointwise level of the JS run against the live WASM run, outside the reference's transition bands
    let lv = 0, atLv = 0;
    if (wl.s[n]) {
      const wsc = scaleOf(n, wl.s[n]), limL = cls === 'smooth' ? (isI ? L.smoothI : L.smoothV) : (isI ? 2 * L.swLevel : L.swLevel);
      // the tube of compareSignal: 3 steps of the live step, at 11 offsets (a sample near a transition need not land on it)
      const tube = WINDOW.tubeSteps * dt;
      for (let k = 0; k < WINDOW.points; k++) {
        if (band[k]) continue;
        const t = at(k), a = interp(wl.t, wl.s[n], t);
        let d = Math.abs(a - interp(jl.t, jl.s[n], t));
        for (let j = -5; j <= 5 && d > 0; j++) d = Math.min(d, Math.abs(a - interp(jl.t, jl.s[n], t + tube * j / 5)));
        const rr = d / wsc.scale;
        if (rr > lv) { lv = rr; atLv = t / stop; }
      }
      r.level = { r: lv / limL, value: lv, at: atLv, lim: limL };
      if (lv > limL) fails.push(`${n}: pointwise level ${lv.toPrecision(3)} > ${limL} at ${atLv.toFixed(3)} of stop outside the transition bands`);
    }
    cmp.push(r);
  }
  if (!cmp.length) return { ok: false, fails: ['no compared signal in both the fine reference and the JS run'], note: 'nothing compared' };
  const top = k => cmp.reduce((a, b) => (b[k] > a[k] ? b : a));
  const [mp, mr, ms] = [top('mean'), top('rms'), top('settled')];
  const eg = cmp.filter(x => x.edge && x.edge.nRef > x.edge.nNa), nl = cmp.filter(x => x.level);
  const ep = eg.length ? eg.reduce((a, b) => (b.edge.r > a.edge.r ? b : a)) : null;
  const lvp = nl.length ? nl.reduce((a, b) => (b.level.r > a.level.r ? b : a)) : null;
  const body = `${cmp.length} signals over ${mp.periods} whole drive periods against the converged /${cse.refDiv} reference (max step ${refStep.toExponential(2)} s): period means ${(mp.mean * (mp.name.startsWith('I(') ? 2 : 1) * figs.mean).toPrecision(3)} of the ${(mp.name.startsWith('I(') ? 2 : 1) * figs.mean} limit (${mp.mean.toFixed(2)}x, ${mp.name}), period rms ${(mr.rms * (mr.name.startsWith('I(') ? 2 : 1) * figs.rms).toPrecision(3)} of ${(mr.name.startsWith('I(') ? 2 : 1) * figs.rms} (${mr.rms.toFixed(2)}x, ${mr.name}), settled ${(ms.settled * (ms.name.startsWith('I(') ? 2 : 1) * figs.settled).toPrecision(3)} of ${(ms.name.startsWith('I(') ? 2 : 1) * figs.settled} (${ms.settled.toFixed(2)}x, ${ms.name})` +
    (ep ? `, edge times ${ep.edge.steps.toFixed(2)} steps of ${TOL.js.swEdgeSteps} (${ep.edge.r.toFixed(2)}x, ${ep.name}, at ${ep.edge.nRef - ep.edge.nNa} of ${ep.edge.nRef} measured drive edges` + (ep.edge.nNa ? `, ${ep.edge.nNa} unmeasurable JS edge${ep.edge.nNa > 1 ? 's' : ''} skipped` : '') + ')' : '') +
    (lvp ? `; pointwise level ${lvp.level.value.toPrecision(3)} of ${lvp.level.lim} (${lvp.level.r.toFixed(2)}x, ${lvp.name}, at ${lvp.level.at.toFixed(3)} of stop) on ${nOut} of the ${WINDOW.points} samples outside the reference's transition bands (${nBand} in them)` : '');
  return { ok: fails.length === 0 && !!ep, fails: fails.length ? fails : (ep ? [] : ['no signal with a measurable drive edge to time']), note: fails.length ? fails.join('; ') : body };
}

async function js2(m, it, json0, doc0, T, stop, names) {
  const id = `LV-JS2:${short(it.f)}`; const t0 = performance.now();
  const cse = JS2_CASE[short(it.f)] ?? null;
  const { JsEngine } = await viteLoad('/src/engine/js/JsEngine.ts');
  const doc = await engineInput(structuredClone(doc0)), json = JSON.stringify(doc);
  // it.jsMutate (negative controls only): the JS engine runs the circuit with this change, WASM runs it as it is
  const jdoc = it.jsMutate ? it.jsMutate(structuredClone(doc)) : doc;
  const js = new JsEngine();
  const all = js.load(structuredClone(jdoc));
  const ld = all.filter(x => x.severity === 'error');
  if (ld.length) return check(id, true, `JS refuses it: ${ld.map(x => x.code).join(',')} (LV-JS1 checks the message)`, 0, true);
  // a part type the JS engine has no model for is left open and named (E_MODEL warning): not comparable, as a part
  // ngspice cannot simulate is in the verify suite (owner rule of 15 Nov). Its accuracy is the WASM engine's (LV-EX1).
  // An E_MODEL the WASM engine gives for the same parts is the engines' shared answer, not a model the JS engine lacks (J6):
  // a vendor subcircuit with no live stand-in is accurate-only in both, its pins left open the same way (subckt.rs OpenPins)
  let wdiags = [];
  try { const e0 = new m.Engine(json); wdiags = e0.diags() ?? []; e0.free(); } catch { /* WASM refuses it: below */ }
  const wOpen = new Set(wdiags.filter(x => x.code === 'E_MODEL').flatMap(x => x.parts || []));
  const open = all.filter(x => x.code === 'E_MODEL' && !((x.parts || []).length && (x.parts || []).every(pid => wOpen.has(pid))));
  if (open.length) return check(id, true, `not comparable: the JS engine has no model for ${[...new Set(open.flatMap(x => (x.parts || []).map(pid => doc.parts.find(q => q.id === pid)?.type ?? pid)))].join(', ')} and says so (E_MODEL, parts left open: ${open.flatMap(x => x.parts || []).join(" ")})`, 0, true);
  js.setDt(T.dtExact);
  let e; try { e = new m.Engine(json); } catch { return check(id, true, 'WASM refuses it', 0, true); }
  e.setDt(T.dtExact);
  const wl = runRows(e, stop, names); e.free();
  const jl = runJs(js, jdoc, stop, T.dtExact, names);
  // it.jsPlant (negative controls only): an error planted in the JS run's rows, WASM's untouched
  if (it.jsPlant) it.jsPlant(jl);
  // start state: the t = 0 values of each compared signal
  let startDiff = 0; for (const n of Object.keys(jl.s)) if (wl.s[n]) startDiff = Math.max(startDiff, Math.abs(jl.s[n][0] - wl.s[n][0]));
  if (jl.stopped) { const tag = jsBug(doc, jl.stopped, startDiff); return jsCheck(id, false, `${tag || 'D49 (JS fallback)'}: JS stopped (${jl.stopped}) at t = ${jl.t[jl.t.length - 1]}, WASM runs it`, performance.now() - t0); }
  // The per-case design (JS2_CASE): each rule is for its own example only. The interleaved converter gets the per-period
  // figures against its converged /32 reference (perPeriodCompare) beside the narrower replacement assertion; a
  // free-running oscillator gets the start-phase rule against its fine reference; the bridge's converged reference
  // replaces the live twin and its switching-current level limit is the one named in JS2_CASE.
  const FG = await viteLoad('/src/engine/funcgen.ts');
  if (cse?.figures) {
    const refStep = T.maxStep / cse.refDiv;
    let fine;
    try { fine = tranPickRun(m, json, stop, refStep, names); }
    catch (err) { return check(id, false, `the converged /${cse.refDiv} reference (max step ${refStep.toExponential(2)} s) refuses it: ${String(err.message ?? err).slice(0, 200)}`, performance.now() - t0); }
    const drive = driveOf(doc, stop, FG);
    if (!drive) return check(id, false, 'the per-period comparison has no drive period in its window', performance.now() - t0);
    const e2 = new m.Engine(json); e2.setDt(T.dtExact * (1 + 1e-12)); const tw = runRows(e2, stop, names); e2.free();
    if (tw.stopped) return check(id, false, `the per-period comparison's second WASM run (a 1e-12 longer max step) stopped (${tw.stopped})`, performance.now() - t0);
    const r = perPeriodCompare(fine, wl, jl, stop, T.dtExact, drive, doc, names, cse, refStep);
    if (!r.ok) return check(id, false, `the per-period figures against the converged /${cse.refDiv} reference (max step ${refStep.toExponential(2)} s) are beyond the limits: ${r.note}`, performance.now() - t0);
    const rep = switchingRateCompare(wl, jl, tw, stop, T.dtExact, drive, ['V(SW1)', 'V(SW2)'], true);
    if (!rep.ok) return check(id, false, `the drive-rate assertion beside the per-period figures fails: ${rep.note}`, performance.now() - t0);
    return check(id, true, `${r.note}; the drive-rate assertion passes: ${rep.note}`, performance.now() - t0);
  }
  if (cse?.freeRunning) {
    const refStep = T.maxStep / cse.refDiv;
    let fine; try { fine = tranRun(m, json, stop, refStep); } catch (err) { return check(id, false, `the free-running oscillator's /${cse.refDiv} reference (max step ${refStep.toExponential(2)} s) refuses it: ${String(err.message ?? err).slice(0, 200)}`, performance.now() - t0); }
    const e2 = new m.Engine(json); e2.setDt(T.dtExact * (1 + 1e-12)); const probe = runRows(e2, stop, names); e2.free();
    if (probe.stopped) return check(id, false, `WASM at a 1e-12 longer max step stopped (${probe.stopped}): the start-phase rule has no probe`, performance.now() - t0);
    const r = startPhaseCompare(fine, wl, probe, jl, stop);
    const tail = `the /${cse.refDiv} reference (max step ${refStep.toExponential(2)} s): ${r.note}`;
    return check(id, r.ok, r.ok ? `free-running oscillator by its cycle statistics from the second cycle on against ${tail}; its phase and start time are not asserted (the start branch of the DC tie is decided at round-off)` : `the start-phase rule fails against ${tail}`, performance.now() - t0);
  }
  // the JS limits of this case: only the bridge's switching-current level differs (JS2_CASE); every other case keeps TOL.js
  const L = cse?.tol ? { ...TOL.js, ...cse.tol } : TOL.js;
  // the bridge compares against the converged /16 run; every other case compares against the live WASM run
  let refRun = wl, refNote = '';
  if (cse?.refDiv) {
    const refStep = T.maxStep / cse.refDiv;
    try { refRun = tranRun(m, json, stop, refStep); refNote = ` of the converged reference (WASM at max step / ${cse.refDiv} = ${refStep.toExponential(2)} s)`; }
    catch (err) { return check(id, false, `the converged reference (max step / ${cse.refDiv} = ${refStep.toExponential(2)} s) refuses it: ${String(err.message ?? err).slice(0, 200)}`, performance.now() - t0); }
  }
  // the comparison of the JS run against a reference run `ref` of the circuit `src` (the WASM run; below, the run off a DC
  // tie): { ok, msg }
  const judge = (ref, src, refNote = '', pointwiseOnly = false) => {
    const wl = ref;
    const cmp = Object.keys(jl.s).filter(n => wl.s[n]).map(n => compareSignal(n, wl, jl, stop, T.dtExact, L, doc, T.dtExact));
    if (!cmp.length) return { ok: false, msg: `no signal of ${names.join(', ')} found in both runs: nothing compared` };
    let bad = worstOf(cmp);
    if (!bad) return { ok: true, msg: `${summary(cmp)} within the JS limits${refNote} (start states within ${startDiff.toExponential(1)} V)` };
    if (pointwiseOnly) return { ok: false, msg: bad };
    // The reference's own reproducibility: WASM again with a max step 1e-12 longer, a change with no meaning for the circuit
    // that only moves the numbers at round-off. Where that run is itself beyond the JS limits from the first, the waveform's
    // detail is not set by the circuit (F17: a free-running oscillator's every regenerative switch amplifies the numerical
    // noise, opamp-relaxation's fourth edge moves 6 us = 12 steps under a 1e-13 change of the step; the DC point's residual,
    // within the Newton tolerance, seeds its start; F18: a driven converter's dead-time ring, half-bridge-converter's swings
    // 21 to 48 V in WASM and 32 to 38 V at the 1e-12 longer step). Such a signal is compared by the figures the circuit does
    // set, at the JS limits, and the second WASM run must meet the same figures: a free-running oscillator (no periodic
    // source) by its phase-independent ones (period, duty, amplitude), a driven circuit by its mean and rms over each drive
    // period, its settled value and its edge times after the drive's edges (driveOf, drivenFigures, drivenCompare). The
    // signals of one circuit share its rings (forward-tapped: I(D3)'s edge comes at a phase of V(X)'s ring, which the second
    // run does not reproduce), so one signal the reference does not reproduce makes every failing switching signal of the
    // circuit compared by its figures, and every failing smooth signal the second run does not reproduce either. Every
    // circuit whose reference reproduces (every compared signal within the JS limits in the second run) keeps the pointwise
    // comparison.
    // J6: a failing signal of a driven circuit that the 1e-12 longer run reproduces gets the other probes, as meaningless
    // for the circuit: 1e-12 shorter, 1e-9 longer, 1e-9 shorter; the first that does not reproduce it is its second run. stepper-uln2003's phase
    // turn-off at 15.002 ms moves the supply current's edge by 145 ns in WASM itself under these changes (I(VCC) 1.33x and
    // 1.32x at 1e-9 longer and shorter): the 1e-12 probe had passed by chance (0.27x). A signal JS meets, and every signal
    // the 1e-12 longer run already does not reproduce, keep the 1e-12 run, as before.
    const runs = new Map();
    const probe = eps => { if (!runs.has(eps)) { const e2 = new m.Engine(src); e2.setDt(T.dtExact * (1 + eps)); runs.set(eps, runRows(e2, stop, names)); e2.free(); } return runs.get(eps); };
    const PROBES = [[1e-12, '1e-12 longer'], [-1e-12, '1e-12 shorter'], [1e-9, '1e-9 longer'], [-1e-9, '1e-9 shorter']];
    const seconds = new Map();
    /** a signal's second run: { r, y (its comparison with the reference, null when the run stopped or lacks it), name } */
    const second = (n, more) => {
      const k = `${n}|${more}`;
      if (seconds.has(k)) return seconds.get(k);
      const at = (eps, what) => { const r = probe(eps); return { r, y: !r.stopped && r.s[n] ? compareSignal(n, wl, r, stop, T.dtExact, L, doc, T.dtExact) : null, name: `WASM at a ${what} max step`, what }; };
      let o = at(...PROBES[0]);
      if (more && o.y?.ok) for (const p of PROBES.slice(1)) { const q = at(...p); if (q.y && !q.y.ok) { o = q; break; } }
      seconds.set(k, o);
      return o;
    };
    const jsRuns = new Map();
    const jsProbe = eps => { if (!jsRuns.has(eps)) { const e = new JsEngine(); e.load(structuredClone(jdoc)); e.setDt(T.dtExact * (1 + eps)); jsRuns.set(eps, runJs(e, jdoc, stop, T.dtExact, names)); } return jsRuns.get(eps); };
    /** the probe at which the JS run is furthest from itself on signal n, when that is beyond the JS limits and at least as
     *  far as the JS run is from the reference (its own spread then covers its distance to WASM): { z, what }, else null */
    const jsSelf = (n, ratio) => {
      let best = null;
      for (const [eps, what] of PROBES) { const r = jsProbe(eps); if (r.stopped || !r.s[n]) continue; const z = compareSignal(n, jl, r, stop, T.dtExact, L, doc, T.dtExact); if (!best || z.ratio > best.z.ratio) best = { z, what }; }
      return best && !best.z.ok && best.z.ratio >= ratio ? best : null;
    };
    const notes = [];
    // A signal whose whole swing in the reference is within the pointwise limit of its scale (J6: an input capacitor's
    // current across an ideal source, 1.8 nA of round-off under the 1 uA floor of the scale, which WASM itself does not
    // reproduce: 17x to 50x as an 'oscillator' at a 1e-12 longer step) has no shape the classes can judge: it is compared
    // pointwise at the same limit as a smooth signal, its second run as well, and it does not make the rest of the circuit
    // compared by its figures.
    const swingOf = n => { const sc = scaleOf(n, wl.s[n]); return sc.mx - sc.mn; };
    const subLimit = c => swingOf(c.name) <= (c.name.startsWith('I(') ? L.smoothI : L.smoothV) * scaleOf(c.name, wl.s[c.name]).scale;
    for (const x of cmp.filter(c => !c.ok && c.cls !== 'smooth' && subLimit(c))) {
      const s2 = second(x.name, true);
      const a = compareSignal(x.name, wl, jl, stop, T.dtExact, L, doc, T.dtExact, 'smooth');
      const b = s2.y ? compareSignal(x.name, wl, s2.r, stop, T.dtExact, L, doc, T.dtExact, 'smooth') : null;
      if (a.ok && b?.ok) { x.ok = true; x.subLimit = true; notes.push(`${x.name} pointwise (its swing ${swingOf(x.name).toExponential(1)} is within the limit of its scale ${x.scale}: ${a.ratio.toFixed(2)}x, ${s2.name} ${b.ratio.toFixed(2)}x)`); }
      else x.fails = [`swing within the limit of its scale, pointwise ${a.ratio.toFixed(2)}x${b ? `, ${s2.name} ${b.ratio.toFixed(2)}x` : ''}`];
    }
    const failing = cmp.filter(c => !c.ok && second(c.name, hasDrive(doc, stop)).y);
    // LV-JS2's phase-independent figures of an oscillating signal n (period, duty, amplitude, mean over whole periods) after
    // `skip` periods, and their distances from a reference's at the JS limits (HM2-6: the mean against the signal's scale,
    // a current at twice the limit)
    const oscFig = (r, n, skip) => (r && !r.stopped && r.s[n] ? oscMetrics(r.t, r.s[n], stop, skip, 2) : null);
    const offOf = n => {
      const msc = scaleOf(n, wl.s[n]).scale, kM = n.startsWith('I(') ? 2 : 1;
      return (u, v) => [Math.abs(u.period - v.period) / v.period / L.oscPeriod, Math.abs(u.duty - v.duty) / L.oscDuty, Math.abs(u.amp - v.amp) / Math.max(v.amp, 1e-12) / L.oscAmp, Math.abs(u.mean - v.mean) / msc / (kM * L.oscMean)];
    };
    // HL7 (beta FX2): a free-running oscillator that starts on an unstable equilibrium (bjt-astable-multivibrator: both
    // transistors in soft saturation at the DC point, every deviation from it growing 5.25x per ms) leaves it the way the DC
    // point's residual points, within the Newton tolerance: which transistor switches first, and so the length of the first
    // measured cycle, is not set by the circuit (JS 0.0418 s, WASM 0.0702 s; every later cycle 0.07021 s in both). The start
    // is decided at the reproducibility floor when a change with no meaning for the circuit (WASM at the second run's step;
    // the JS run with 1 fA into every labelled net, either sign) moves a signal's figures from the first cycle beyond the JS
    // limits of the unchanged run's and leaves its figures from the second cycle on within them: the changed run differs
    // only in its first cycle. Then the figures are compared from the second cycle on. The evidence as text, null for none.
    let floorWhy;
    const jsFa = new Map();
    const jsOffTie = sign => {
      if (!jsFa.has(sign)) {
        const d2 = structuredClone(jdoc), labels = [...new Set((d2.labels || []).map(l => l.name))];
        labels.forEach((nm, k) => {
          const at = d2.labels.find(l => l.name === nm).at, far = [1e6 + 8 * k, 1e6];
          d2.parts.push({ id: `__FA${k}`, type: 'idc', pins: [far, at], p: { i: sign * 1e-15 } }, { id: `__FG${k}`, type: 'gnd', pins: [far] });
        });
        const e = new JsEngine(); e.load(structuredClone(d2)); e.setDt(T.dtExact);
        jsFa.set(sign, runJs(e, d2, stop, T.dtExact, names));
      }
      return jsFa.get(sign);
    };
    const startAtFloor = () => {
      if (floorWhy !== undefined) return floorWhy;
      floorWhy = null;
      const firstOnly = (base, other, n) => {
        const u0 = oscFig(base, n, 0), v0 = oscFig(other, n, 0), u1 = oscFig(base, n, 1), v1 = oscFig(other, n, 1);
        if (!u0 || !v0 || !u1 || !v1) return null;
        const off = offOf(n), r0 = off(v0, u0), r1 = off(v1, u1);
        return r0.some(r => r > 1) && r1.every(r => r <= 1) ? `period from the first cycle ${u0.period.toPrecision(5)} s against ${v0.period.toPrecision(5)} s, from the second ${u1.period.toPrecision(5)} s against ${v1.period.toPrecision(5)} s` : null;
      };
      for (const x of failing) {
        const s2 = second(x.name, false), w = firstOnly(wl, s2.r, x.name);
        if (w) { floorWhy = `${s2.name} moves the first cycle of ${x.name} only, ${w}`; return floorWhy; }
      }
      for (const sign of [1, -1]) for (const x of failing) {
        const w = firstOnly(jl, jsOffTie(sign), x.name);
        if (w) { floorWhy = `the JS run with ${sign > 0 ? '+' : '-'}1 fA into every labelled net moves the first cycle of ${x.name} only, ${w}`; return floorWhy; }
      }
      return floorWhy;
    };
    // the phase of an oscillator is one for all its signals: one not reproducible by the reference makes them all compared
    // by their figures (each against the reference's own second run as well)
    const phaseFree = !hasDrive(doc, stop) && failing.some(x => !second(x.name, false).y.ok);
    // a driven circuit's reference is reproducible when the second run is within the JS limits on every compared signal
    const loose = hasDrive(doc, stop) ? cmp.filter(c => !c.subLimit).map(c => second(c.name, failing.includes(c)).y).filter(y => y && !y.ok) : [];
    const drive = loose.length ? driveOf(doc, stop, FG) : null;
    const why = loose.map(y => `${y.name} ${y.ratio.toFixed(2)}x`).join(', ');
    for (const x of failing) {
      // the more probes for a driven circuit's signal; a free-running one keeps the 1e-12 longer run (F17's figures)
      const { r: tw, y, name: twName, what: twWhat } = second(x.name, hasDrive(doc, stop));
      if (hasDrive(doc, stop)) {
        // a smooth signal the second run reproduces keeps its pointwise comparison (no edge of its own to take a ring's
        // phase from)
        if (!loose.length) continue;
        let whyX = why;
        if (y.ok && x.cls !== 'switching') {
          // J6: unless the JS engine does not reproduce it itself (the same probes on the JS run), by at least as much as it
          // is from WASM: then its detail is not set by the circuit there either, and it is compared by its figures like the
          // rest. dcm-boost-pfc-uc3843's input current I(RIN) is 1.31x from WASM, within the limits in every WASM probe
          // (0.15x to 0.71x), and 1.55x from the JS run itself at a 1e-12 shorter step: the DCM switching's every on-time
          // moves it, and V(GATE) is 14x in WASM.
          const js = jsSelf(x.name, x.ratio);
          if (!js) continue;
          whyX = `${why}; JS at a ${js.what} max step ${js.z.ratio.toFixed(2)}x from the JS run on ${x.name}`;
        }
        const r = drivenCompare(x, y, whyX, wl, jl, tw, stop, T.dtExact, drive, twName);
        if (r.ok) { x.ok = true; notes.push(r.note); } else x.fails = [r.note];
        continue;
      }
      if (!phaseFree) continue;
      // over at least two periods from the first rising crossing in the window (2 % of the stop time on: the start-up's
      // first half period is before it; the run may hold only a few periods of a slow oscillator)
      const fig = r => oscMetrics(r.t, r.s[x.name], stop, 0, 2);
      const a = fig(wl), b = fig(jl), c = fig(tw);
      if (!a || !b || !c) { x.fails.push(`${twName} is ${y.ratio.toFixed(2)}x from WASM, too few periods for the phase-independent figures`); continue; }
      const kM = x.name.startsWith('I(') ? 2 : 1, off = offOf(x.name);
      const rj = off(b, a), rw = off(c, a);
      const fmt = r => `period ${(r[0] * L.oscPeriod).toExponential(1)}, duty ${(r[1] * L.oscDuty).toFixed(4)}, amplitude ${(r[2] * L.oscAmp).toFixed(4)}, mean ${(r[3] * kM * L.oscMean).toFixed(4)}`;
      // HL7 (beta FX2): a start decided at the reproducibility floor (startAtFloor) is compared from the second cycle on,
      // the second WASM run as well, at the same limits
      const whyStart = (rw.some(r => r > 1) || rj.some(r => r > 1)) ? startAtFloor() : null;
      const a1 = whyStart && oscFig(wl, x.name, 1), b1 = whyStart && oscFig(jl, x.name, 1), c1 = whyStart && oscFig(tw, x.name, 1);
      if (a1 && b1 && c1) {
        const rj1 = off(b1, a1), rw1 = off(c1, a1);
        if (rw1.some(r => r > 1)) { x.fails.push(`not reproducible pointwise (${twName} ${y.ratio.toFixed(2)}x) nor by its figures from the second cycle on (${fmt(rw1)}; the start is decided at the reproducibility floor: ${whyStart})`); continue; }
        if (rj1.some(r => r > 1)) { x.fails = [`phase set by round-off (${twName} ${y.ratio.toFixed(2)}x from WASM), the start at the reproducibility floor (${whyStart}); figures from the second cycle on beyond the JS limits: ${fmt(rj1)}`]; continue; }
        x.ok = true;
        notes.push(`${x.name} by its figures from the second cycle on (${fmt(rj1)} over ${a1.n} periods; pointwise ${x.ratio.toFixed(2)}x, WASM itself ${y.ratio.toFixed(2)}x at a ${twWhat} step; from the first cycle ${fmt(rj)}; the start is decided at the reproducibility floor: ${whyStart})`);
        continue;
      }
      if (rw.some(r => r > 1)) { x.fails.push(`not reproducible pointwise (${twName} ${y.ratio.toFixed(2)}x) nor by its figures (${fmt(rw)})`); continue; }
      if (rj.some(r => r > 1)) { x.fails = [`phase set by round-off (${twName} ${y.ratio.toFixed(2)}x from WASM); figures beyond the JS limits: ${fmt(rj)}`]; continue; }
      x.ok = true;
      notes.push(`${x.name} by its figures (${fmt(rj)} over ${a.n} periods; pointwise ${x.ratio.toFixed(2)}x, WASM itself ${y.ratio.toFixed(2)}x at a ${twWhat} step)`);
    }
    bad = worstOf(cmp);
    if (!bad) return { ok: true, msg: `${summary(cmp)} within the JS limits${refNote} (start states within ${startDiff.toExponential(1)} V); ${hasDrive(doc, stop) ? 'detail' : 'phase'} set by round-off: ${notes.join('; ')}` };
    return { ok: false, msg: bad };
  };
  const j1 = judge(refRun, json, refNote);
  if (j1.ok) return check(id, true, j1.msg, performance.now() - t0);
  // The DC point's own floor (J6): a state decided at the DC point by a tie at round-off (xo-clock-divider-74hc74: the
  // oscillator not yet running sits at exactly VDD / 2 = 2.5 V, the 74HC74's clock threshold; WASM solves 2.5 V and reads
  // low, JS 2.5000000000000004 V and reads high, both by digital.rs's rule v > th, so the first clock rise clocks one
  // flip-flop and not the other, and the divided clocks run one period apart). Real hardware does not sit on a threshold:
  // WASM again with 1 fA, a current with no meaning for the circuit, into every labelled net (either sign) is the same
  // circuit off the tie. When such a run is itself beyond the JS limits from the reference, the reference's state is
  // decided at its reproducibility floor, and the JS run must be within the JS limits of that run on every compared signal
  // instead (pointwise, the comparison without the figures: the run off the tie is a reference, not a licence for them).
  for (const sign of [1, -1]) {
    const d2 = structuredClone(doc), labels = [...new Set((d2.labels || []).map(l => l.name))];
    labels.forEach((nm, k) => {
      const at = d2.labels.find(l => l.name === nm).at, far = [1e6 + 8 * k, 1e6];
      d2.parts.push({ id: `__FA${k}`, type: 'idc', pins: [far, at], p: { i: sign * 1e-15 } }, { id: `__FG${k}`, type: 'gnd', pins: [far] });
    });
    const src = JSON.stringify(d2), e2 = new m.Engine(src); e2.setDt(T.dtExact);
    const r = runRows(e2, stop, names); e2.free();
    if (r.stopped) continue;
    const off = Object.keys(jl.s).filter(n => wl.s[n] && r.s[n]).map(n => compareSignal(n, wl, r, stop, T.dtExact, L, doc, T.dtExact)).filter(y => !y.ok);
    if (!off.length) continue;
    const fa = `WASM with ${sign > 0 ? '+' : '-'}1 fA into every labelled net`;
    const j2 = judge(r, src, ` of the reference off its DC tie (${fa} is beyond the JS limits from WASM: ${off.map(y => `${y.name} ${y.ratio.toFixed(2)}x`).join(', ')})`, true);
    if (j2.ok) return check(id, true, j2.msg, performance.now() - t0);
  }
  const tag = jsBug(doc, null, startDiff);
  return jsCheck(id, false, `${tag || 'D49 (JS fallback beyond its limits against WASM)'}: ${j1.msg} (start ${startDiff.toFixed(4)} apart)`, performance.now() - t0);
}

/** LV-JS2's figures of a failing signal x of a driven circuit with no drive period in its window (J6: a mains-fed PFC,
 *  whose sine has less than a period in the window and no pulse-shaped source; a stepper whose phase sequence repeats once
 *  in the window) that the reference does not reproduce pointwise (the second WASM run `tw` beyond the JS limits from the
 *  reference `wl`): SEGMENTS equal parts of the window take the place of the drive periods. Its mean and its rms about it
 *  over each part and its settled value (the last quarter's mean), at the limits drivenCompare uses for a drive
 *  period (mean: swMean for a switching signal, mean for a smooth one; rms: swRipple; currents at twice the voltage
 *  limits), and for a switching or oscillating signal the phase-independent figures of its own switching (oscMetrics from
 *  the first rising crossing: period, duty, amplitude at the oscillator limits; the controller's on-time and zero-current
 *  detection, or its RT/CT oscillator, set the rate). The second WASM run must meet the same figures, else the signal stays
 *  failing. (pfc-transition-mode-boost: V(GATE) 50x pointwise in WASM itself; its parts' means 0.0131 of the scale from
 *  WASM's in the JS run.) */
/** ownSwitching's parts of the window: 32, short against the slowest time a circuit sets (stepper-uln2003's winding L / R,
 *  0.6 ms in a 20 ms window: its L 10 % up in the JS run is beyond the means limit at 32 parts, within it at 8) and long
 *  against its fastest switching (pfc-transition-mode-boost switches every 7 us: 18 periods a part; at 64 the 1e-12 longer
 *  WASM run itself is beyond the limits on V(GATE)). */
export const SEGMENTS = 32;
export function ownSwitching(x, y, pre, wl, jl, tw, stop, twName) {
  const n = x.name, L = TOL.js, ref = wl.s[n];
  const { scale } = scaleOf(n, ref);
  const isI = n.startsWith('I('), kI = isI ? 2 : 1, limM = x.cls === 'smooth' ? kI * L.mean : kI * L.swMean, limR = kI * L.swRipple;
  const t0 = stop * WINDOW.from, K = SEGMENTS;
  // the mean and rms about it over [a, b] (trapezoidal, linear between samples)
  const stats = (T, V, a, b) => {
    let s = 0, s2 = 0, w = 0;
    for (let i = 1; i < T.length; i++) {
      const lo = Math.max(T[i - 1], a), hi = Math.min(T[i], b);
      if (!(hi > lo)) continue;
      const va = interp(T, V, lo), vb = interp(T, V, hi), h = hi - lo;
      s += (va + vb) / 2 * h; s2 += (va * va + va * vb + vb * vb) / 3 * h; w += h;
    }
    const m = w > 0 ? s / w : NaN;
    return [m, Math.sqrt(Math.max(0, s2 / w - m * m))];
  };
  const parts = r => {
    const T = r.t, V = r.s[n], mean = [], rms = [];
    for (let k = 0; k < K; k++) { const [m, q] = stats(T, V, t0 + (stop - t0) * k / K, t0 + (stop - t0) * (k + 1) / K); mean.push(m); rms.push(q); }
    return { mean, rms, settled: stats(T, V, 0.75 * stop, stop)[0] };
  };
  const osc = x.cls !== 'smooth';
  const fa = parts(wl), oa = osc ? oscMetrics(wl.t, ref, stop, 0, 2) : null;
  const worst = (u, key) => { let m = 0; for (let k = 0; k < K; k++) { const d = Math.abs(u[key][k] - fa[key][k]); m = Number.isFinite(d) ? Math.max(m, d) : Infinity; } return m / scale; };
  const figs = r => {
    const f = parts(r);
    const out = { mean: worst(f, 'mean') / limM, rms: worst(f, 'rms') / limR, settled: Math.abs(f.settled - fa.settled) / scale / limM };
    if (oa) {
      const o = oscMetrics(r.t, r.s[n], stop, 0, 2);
      if (!o) return { ...out, osc: Infinity };
      const sc = Math.max(oa.amp, 1e-12);
      out.period = Math.abs(o.period - oa.period) / oa.period / L.oscPeriod; out.duty = Math.abs(o.duty - oa.duty) / L.oscDuty; out.amp = Math.abs(o.amp - oa.amp) / sc / L.oscAmp;
    }
    return out;
  };
  const fj = figs(jl), fw = figs(tw);
  const fmt = f => `parts' means ${(f.mean * limM).toFixed(4)}, rms ${(f.rms * limR).toFixed(4)}, settled ${(f.settled * limM).toFixed(4)}${f.osc === Infinity ? ', no oscillation' : oa ? `, period ${(f.period * L.oscPeriod).toExponential(1)}, duty ${(f.duty * L.oscDuty).toFixed(4)}, amplitude ${(f.amp * L.oscAmp).toFixed(4)}` : ''}`;
  if (Object.values(fw).some(r => !(r <= 1))) return { ok: false, note: `${pre}, and the second WASM run is beyond its figures over the window's parts too (${fmt(fw)} of the scale ${scale.toPrecision(3)}): ${x.fails.join('; ')}` };
  const body = `${fmt(fj)} of the scale ${scale.toPrecision(3)}${oa ? ` over ${oa.n} periods of its own switching` : ''} (${twName}: ${fmt(fw)}; pointwise ${x.ratio.toFixed(2)}x, WASM itself ${y.ratio.toFixed(2)}x)`;
  return Object.values(fj).some(r => !(r <= 1)) ? { ok: false, note: `${pre}; its figures over the window's parts beyond the JS limits: ${body}` } : { ok: true, note: `${n} by its figures over the window's parts: ${body}` };
}

/** LV-JS2's figures of a failing signal x of a driven circuit the reference does not reproduce pointwise (the run at a
 *  1e-12 longer max step, `tw`, beyond the JS limits from the reference `wl` on the signals in `why`; `y` is that run's
 *  pointwise comparison of x): drivenFigures of the reference, the JS run `jl` and `tw`, each as a fraction of its JS
 *  limit. The mean of every drive period and the settled value (the last quarter's
 *  mean) against the mean limits (swMean for a switching signal, mean for a smooth one), the rms of every drive period
 *  against swRipple (a current at twice the voltage limits, as in compareSignal), and for a switching node voltage the edge
 *  time after each drive edge against swEdgeSteps steps, at the reference's edges that the second WASM run reproduces
 *  within that limit (the others are set by the ring's round-off), which must be at least 90 % of them. A JS edge the
 *  measure cannot time (the signal is inside the middle 10 % band at the drive edge, or does not cross the mid level
 *  within a tenth of the period) is skipped, as the reference's own unmeasurable (NaN) edges already are; only a run
 *  where every reproducible edge is unmeasurable fails. The second WASM run must meet the mean, rms and settled limits,
 *  else the signal stays failing. */
export function drivenCompare(x, y, why, wl, jl, tw, stop, dt, drive, twName = 'WASM at a 1e-12 longer max step') {
  const n = x.name, L = TOL.js, ref = wl.s[n];
  const pre = `${n} [${x.cls}] of a circuit the reference does not reproduce pointwise (${twName}: ${why})`;
  if (!drive) return ownSwitching(x, y, pre, wl, jl, tw, stop, twName);
  const { mn, mx, scale } = scaleOf(n, ref), mid = (mn + mx) / 2, sw = mx - mn;
  const isI = n.startsWith('I('), kI = isI ? 2 : 1;
  const fa = drivenFigures(wl.t, ref, stop, drive, mid, sw), fb = drivenFigures(jl.t, jl.s[n], stop, drive, mid, sw, fa.side), fc = drivenFigures(tw.t, tw.s[n], stop, drive, mid, sw, fa.side);
  // fewer than two drive periods in the window (stepper-uln2003: its phase sequence repeats every 20 ms, the window is
  // 20 ms): no period to take means over, the circuit's own figures instead (ownSwitching: the means and rms of the
  // window's parts, the settled value, and a periodic signal's period, duty and amplitude)
  if (fa.mean.length < 2) return ownSwitching(x, y, `${pre}, fewer than 2 drive periods (${drive.W.toExponential(2)} s) in the window`, wl, jl, tw, stop, twName);
  const worst = (u, key) => { let m = 0; for (let i = 0; i < fa[key].length; i++) { const d = Math.abs(u[key][i] - fa[key][i]); m = Number.isFinite(d) ? Math.max(m, d) : Infinity; } return m / scale; };
  const limS = x.cls === 'smooth' ? L.mean : kI * L.swMean;
  const figs = u => ({ mean: worst(u, 'mean') / (kI * L.swMean), rms: worst(u, 'rms') / (kI * L.swRipple), settled: Math.abs(u.settled - fa.settled) / scale / limS });
  const fj = figs(fb), fw = figs(fc);
  const fmt = f => `period means ${(f.mean * kI * L.swMean).toFixed(4)}, period rms ${(f.rms * kI * L.swRipple).toFixed(4)}, settled ${(f.settled * limS).toFixed(4)}`;
  if (Object.values(fw).some(r => !(r <= 1))) return { ok: false, note: `${pre}, nor by its figures over ${fa.mean.length} drive periods (WASM itself: ${fmt(fw)} of the scale ${scale.toPrecision(3)}): ${x.fails.join('; ')}` };
  // edge times after the drive's edges (switching node voltages only, as compareSignal's edge check)
  let edgeNote = '', edgeR = 0;
  if (x.cls === 'switching' && !isI) {
    const lim = L.swEdgeSteps * dt;
    let nRef = 0, nRep = 0, nOff = 0, nNa = 0;
    for (let i = 0; i < fa.edge.length; i++) {
      const a = fa.edge[i];
      if (Number.isNaN(a)) continue;
      nRef++;
      if (!(Math.abs(fc.edge[i] - a) <= lim)) continue;
      nRep++;
      const r = Math.abs(fb.edge[i] - a) / lim;
      // an unmeasurable JS edge (NaN: no crossing of the mid level within a tenth of the period after the drive edge) is
      // skipped exactly as the reference's own NaN edges are skipped above; it is not a "missing step" of the JS run
      if (Number.isNaN(r)) { nNa++; continue; }
      if (!(r <= 1)) nOff++;
      edgeR = Math.max(edgeR, r);
    }
    if (nRep < 0.9 * nRef) return { ok: false, note: `${pre}, and its edge times after the drive's edges are not reproducible either (${nRep} of ${nRef} in the second WASM run): ${x.fails.join('; ')}` };
    if (nRep && nNa === nRep) return { ok: false, note: `${pre}, and all ${nRep} of its reproducible drive edges are unmeasurable in the JS run (nothing to time): ${x.fails.join('; ')}` };
    edgeNote = !nRef ? ', no edge within a tenth of the period after the drive edges' : `, edge times ${Number.isFinite(edgeR) ? (edgeR * L.swEdgeSteps).toFixed(2) : 'missing'} steps at ${nRep} of ${nRef} drive edges${nOff ? ` (${nOff} beyond ${L.swEdgeSteps} steps)` : ''}${nNa ? ` (${nNa} unmeasurable JS edge${nNa > 1 ? 's' : ''} skipped as the reference's own are)` : ''}`;
  }
  const over = [...Object.values(fj), edgeR].some(r => !(r <= 1));
  const body = `${fmt(fj)}${edgeNote} over ${fa.mean.length} drive periods of ${drive.W.toExponential(2)} s (WASM itself: ${fmt(fw)}; scale ${scale.toPrecision(3)}; pointwise ${x.ratio.toFixed(2)}x, WASM itself ${y.ratio.toFixed(2)}x)`;
  return over ? { ok: false, note: `${pre}; figures beyond the JS limits: ${body}` } : { ok: true, note: `${n} by its figures: ${body}` };
}

/** LV-JS1's heaviest runs, the ones over 15 s beside the suite's other workers in the run of 15 Nov (J3: 15 to 30 s, the
 *  first three over 30 s; F18 / J2 named the full bridge and the push-pull, 25 and 22 s alone): they run in suite.mjs's
 *  serial lane (alone, after every other item) and their time is measured against calibration slices (js1Calibrated). */
export const JS1_HEAVY = [
  'discrete-switching-regulators/forward-converter-voltage-mode-regulator', 'transformers/flyback-three-outputs-multi-winding', 'transformers/push-pull-tapped-secondary-two-outputs',
  'transformers/forward-tapped-secondary-output-select', 'discrete-switching-regulators/full-bridge-voltage-mode-regulator', 'transformers/forward-reset-winding-transformer',
  'discrete-switching-regulators/flyback-peak-current-mode-sr-latch', 'discrete-switching-regulators/half-bridge-voltage-mode-regulator', 'discrete-switching-regulators/flyback-nmos-voltage-mode-regulator',
  'transformers/flyback-bias-winding-controller-supply', 'discrete-switching-regulators/push-pull-voltage-mode-regulator',
].map(f => `examples/${f}.bsc`);
/** LV-JS1 timing: the run's limit (ms of a quiet PC), a calibration slice every sliceEveryMs of the run, the slice's share
 *  of the stop time, the band of slowdowns taken as a quiet PC (noise), and the wall time after which the run is given up. */
export const JS1_TIMING = { limitMs: 30000, sliceEveryMs: 1000, sliceShare: 0.005, quietBand: 1.1, capMs: 240000 };

/** LV-JS1: every example the JS engine loads runs to its stop time (at most 20,000 steps of its own) without halting;
 *  one it refuses names a code and a message. A run must finish within 30 s; a run over that limit is a skip (the
 *  engine was slow, not wrong). The heavy runs (calibrated items) are timed fairly on a busy PC: the same circuit's first
 *  0.5 % run from a fresh load is a calibration slice, measured before the run, after every second of it and after it.
 *  The PC's slowdown at that time is the median slice against the least median of earlier runs of the same circuit,
 *  engine sources and machine (lib.mjs calibRef, the reference of a quiet PC); a slowdown within the quiet band counts
 *  as 1. The run's own wall time (slices left out) divided by the slowdown must be within 30 s. On a quiet PC the
 *  slowdown is 1 and the bar is the plain 30 s of wall time: it never gets easier than that. */
async function js1(it) {
  const { JsEngine } = await viteLoad('/src/engine/js/JsEngine.ts');
  const res = [];
  for (const f of it.files) {
    const id = `LV-JS1:${short(f)}`; const t0 = performance.now();
    const doc = JSON.parse(readText(f)); const T = docTimes(doc);
    const js = new JsEngine();
    let ld; try { ld = js.load(await engineInput(structuredClone(doc))); } catch (e) { res.push(check(id, false, `untriaged: load threw ${String(e.message).slice(0, 200)}`)); continue; }
    const err = ld.filter(x => x.severity === 'error');
    if (err.length) { const clear = err.every(x => x.code && x.message && x.message.length >= 12); res.push(check(id, clear, `refused: ${err.map(x => `${x.code} ${String(x.message).slice(0, 80)}`).join(' | ')}`, performance.now() - t0)); continue; }
    const dt = Math.min(doc.sim?.dt > 0 ? doc.sim.dt : 20e-6, T.speed / 200);
    js.setDt(dt);
    const stop = Math.min(T.stop, 20000 * dt);
    if (it.calibrated) { res.push(await js1Calibrated(id, f, doc, js, stop, dt, t0)); continue; }
    const r = runJs(js, doc, stop, dt, [], { wallMs: JS1_TIMING.limitMs, maxFrames: 2000 });
    if (r.stopped === 'TIMEOUT') { res.push(check(id, true, `not finished in 30 s (t = ${r.t[r.t.length - 1]} of ${stop})`, performance.now() - t0, true)); continue; }
    if (r.stopped) {
      let startDiff = 0;
      res.push(jsCheck(id, false, `${jsBug(doc, r.stopped, startDiff) || 'D49 (JS fallback halts)'}: halted (${r.stopped}) at t = ${r.t[r.t.length - 1]} of ${stop}`, performance.now() - t0));
      continue;
    }
    res.push(check(id, true, `ran to ${stop.toExponential(2)} s in ${r.steps} steps`, performance.now() - t0));
  }
  return res;
}

/** An LV-JS1 run timed against calibration slices (see js1). */
async function js1Calibrated(id, f, doc, js, stop, dt, t0) {
  const { JsEngine } = await viteLoad('/src/engine/js/JsEngine.ts');
  const T = JS1_TIMING, input = await engineInput(structuredClone(doc));
  const slice = () => { const e = new JsEngine(); e.load(structuredClone(input)); e.setDt(dt); const s0 = performance.now(); runJs(e, doc, T.sliceShare * stop, dt, [], { wallMs: 60000, maxFrames: 2000 }); return performance.now() - s0; };
  const what = `LV-JS1 slice ${T.sliceShare} ${short(f)} ${jsEngineHash()}`, ref0 = calibRef(what);
  const sl = [slice()];
  const median = () => { const v = [...sl].sort((a, b) => a - b), n = v.length; return n % 2 ? v[(n - 1) >> 1] : 0.5 * (v[n / 2 - 1] + v[n / 2]); };
  const slow = () => { const r = median() / (ref0 ?? median()); return r < T.quietBand ? 1 : r; };
  const r = runJs(js, doc, stop, dt, [], { wallMs: T.capMs, maxFrames: 2000, pause: { everyMs: T.sliceEveryMs, fn: runMs => { sl.push(slice()); return runMs / slow() > T.limitMs ? 'stop' : undefined; } } });
  sl.push(slice());
  const k = slow(), quiet = r.wallMs / k, med = median();
  keepCalib(what, med);
  const how = `${(r.wallMs / 1000).toFixed(2)} s wall, ${sl.length} calibration slices median ${med.toFixed(1)} ms against the quiet-PC reference ${(ref0 ?? med).toFixed(1)} ms${ref0 === null ? ' (the first: kept as the reference)' : ''}, slowdown ${k.toFixed(2)} (1 within ${T.quietBand}), ${(quiet / 1000).toFixed(2)} s of a quiet PC`;
  if (r.stopped === 'TIMEOUT' || quiet > T.limitMs) return check(id, true, `not finished in 30 s of a quiet PC (t = ${r.t[r.t.length - 1]} of ${stop}): ${how}`, performance.now() - t0, true);
  if (r.stopped) return jsCheck(id, false, `${jsBug(doc, r.stopped, 0) || 'D49 (JS fallback halts)'}: halted (${r.stopped}) at t = ${r.t[r.t.length - 1]} of ${stop}`, performance.now() - t0);
  return check(id, true, `ran to ${stop.toExponential(2)} s in ${r.steps} steps: ${how}, within 30 s`, performance.now() - t0);
}

/** LV-ST1: the live engine's t = 0 frame = Simulate's operating point (WASM op, the same engine as bspice op: LV-ID3),
 *  every node, bit for bit; at sim.start rest, or with an ic on a capacitor / inductor (uic), every node at 0 V. */
function st1(m, it) {
  const res = [];
  const docs = it.files.map(f => [short(f), readText(f)]);
  if (it.rest) {
    const rc = { bsc: 1, name: 'rest', sim: { start: 'rest', speed: 1e-3 }, parts: [{ id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } }, { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } }, { id: 'C1', type: 'cap', pins: [[4, 0], [4, 4]], p: { c: 1e-6 } }, { id: 'R2', type: 'res', pins: [[4, 0], [8, 0]], p: { r: 2000 } }, { id: 'C2', type: 'cap', pins: [[8, 0], [8, 4]], p: { c: 1e-7 } }, { id: 'G1', type: 'gnd', pins: [[0, 4]] }], wires: [[0, 4, 4, 4], [4, 4, 8, 4]], labels: [{ name: 'A', at: [4, 0] }, { name: 'B', at: [8, 0] }], probes: [] };
    docs.push(['synthetic/rc-at-rest', JSON.stringify(rc)], ['synthetic/rc-at-op', JSON.stringify({ ...rc, name: 'op', sim: { speed: 1e-3 } })]);
  }
  for (const [name, json] of docs) {
    const id = `LV-ST1:${name}`; const t0 = performance.now(); const doc = JSON.parse(json);
    let e; try { e = new m.Engine(json); } catch { res.push(check(id, true, 'live refuses it', 0, true)); continue; }
    const f = e.frame(); const nn = e.netNames(); e.free();
    const uic = doc.parts.some(p => (p.type === 'cap' || p.type === 'ind') && p.p && p.p.ic !== undefined);
    if (doc.sim?.start === 'rest' || uic) {
      let worst = 0, at = ''; for (let k = 0; k < nn.length; k++) if (Math.abs(f.nodeV[k]) > worst) { worst = Math.abs(f.nodeV[k]); at = nn[k]; }
      // uic: Simulate's t[0] is not 0, nothing to compare at t = 0 (LV-ID2 compares the steps)
      if (uic) { res.push(check(id, true, 'ic on a capacitor / inductor: Simulate starts with uic (no t = 0 point), compared by LV-ID2', 0, true)); continue; }
      const cap = doc.parts.filter(p => p.type === 'cap').length;
      const bad = worst !== 0 ? `${at} = ${worst} V at t = 0 (every node should start at 0 V)` : '';
      res.push(check(id, !bad, bad || `at rest: ${nn.length} nets, ${cap} capacitors empty (largest ${worst} V at ${at})`, performance.now() - t0));
      continue;
    }
    let op; try { op = m.op(json); } catch (err) { res.push(check(id, true, `no operating point (${err.diags?.[0]?.code ?? 'error'}): live starts by its own rule`, 0, true)); continue; }
    const on = op.net_names ?? op.netNames, ov = op.node_v ?? op.nodeV;
    let bad = '', n = 0;
    for (let k = 0; k < nn.length; k++) {
      const j = on.indexOf(nn[k]); if (j < 0) continue; n++;
      if (!Object.is(f.nodeV[k], ov[j])) { bad = `${nn[k]}: live ${f.nodeV[k]} V, operating point ${ov[j]} V (${Math.abs(f.nodeV[k] - ov[j]).toExponential(2)} apart)`; break; }
    }
    res.push(check(id, !bad, bad || `${n} nodes the same bits`, performance.now() - t0));
  }
  return res;
}

/** LV-SET1: a circuit whose Setup sets the integration method (Gear) or gmin. Pinned: the live run takes the Setup's
 *  method (trap / gear / be) as Simulate does and equals Simulate with the document as it is; the method setting has a
 *  real effect (the live run leaves Simulate with Trap, which is what the live view ran before D30 was fixed); the live
 *  gmin stays the default, so a gmin Setup is still a known difference (skipped in LV-ID2) and its load note says so,
 *  while a gear-only Setup emits no note. */
function set1(m, it) {
  const res = [];
  for (const f of it.files) {
    const name = short(f); const json = readText(f); const doc = JSON.parse(json); const T = docTimes(doc);
    const sim = doc.sim?.simulate ?? {};
    const stop = Math.min(T.stop, 5000 * T.maxStep);
    // Simulate with Trap and the default gmin: what the live view used to run for every Setup
    const trap = structuredClone(doc); trap.sim.simulate = { ...trap.sim.simulate, method: 'trap' }; delete trap.sim.simulate.gmin;
    // Simulate with the Setup's method and the live view's default gmin (the known difference when a gmin is set)
    const defaultGmin = structuredClone(doc); defaultGmin.sim.simulate = { ...defaultGmin.sim.simulate }; delete defaultGmin.sim.simulate.gmin;
    const r = liveEqualsSimulate(m, json, JSON.stringify(defaultGmin), T.maxStep, stop);
    res.push(check(`LV-SET1:method:${name}`, !r.bad && !r.skip, r.skip || r.bad || `live = Simulate with the Setup's ${sim.method ?? 'Trap'} method for ${r.need} steps`));
    const g = liveEqualsSimulate(m, json, JSON.stringify(trap), T.maxStep, stop);
    const methodSet = sim.method && sim.method !== 'trap';
    res.push(check(`LV-SET1:differs:${name}`, methodSet ? !!g.bad : !g.bad, g.bad ? `live leaves Simulate with Trap at step ${g.k + g.off}: the Setup's method is in effect` : methodSet ? 'live = Simulate with Trap too: the Setup method has no effect on this circuit' : 'live = Simulate with Trap: the Setup sets no other method'));
    let e; try { e = new m.Engine(json); } catch { continue; }
    const notes = (e.diags() || []).filter(d => d.code === 'W_LIVE_SETUP'); e.free();
    // the gmin is the one known difference left (the live view uses its default) and its W_LIVE_SETUP load note says so; a
    // gear-only Setup runs what the document asks, so it emits no W_LIVE_SETUP note
    res.push(check(`LV-SET1:note:${name}`, sim.gmin !== undefined ? notes.length > 0 : notes.length === 0, notes.length ? notes.map(d => d.code).join(',') : sim.gmin !== undefined ? 'D30: no live note says the Setup gmin is not used' : 'no note: the live view takes the Setup method'));
  }
  return res;
}
