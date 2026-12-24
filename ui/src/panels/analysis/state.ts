// Analysis view state: chosen kind, parameters per kind, last result, cross-probed traces.
import { signal, effect, batch } from '@preact/signals';
import { runAnalysis, analysisDoc, addTracesFromAll, reprobe, analysisNetMap, needsAccurate } from '@/shell/adapters';
import { memoryWarning, preRunPoints, type MemoryWarning } from './runMemory';
import { ALL_BUDGET, thinSlices } from './tranCore';
import { showToast, logActivity, viewMode, openDialog, closeDialog } from '@/state/ui';
import { crossProbe, probeRequest, netHighlight, onChange, root, activeDoc, docs, doc, applyOps, sheetPath, topology } from '@/state/circuit';
import type { BscProbe, Pt } from '@/engine/types';
import { defaults, FIELDS, KIND_LABEL, kindInText, engText } from './fields';
import { parseEng, eng } from '@/shell/format';
import { failFromSaved, failToSaved } from './failure';
import { prettyNetText } from '@/editor/netname';
import { pickOnSchematic } from '@/editor/signals';
import * as D from '@/agent/desktop';
import { cancelPool } from './pool';
import { defaultStepParam, stepValues } from './engineRun';
import { stepRefusals, stepWords } from './stepRuns';
import { noiseDefaults } from './noisePz';
import { loopDefaults, breakFromClick } from './loopGain';
import { setupProblem, sourceToFill } from './setup-check';
import { referenceOf, addReference, MAX_REFS, type Reference } from './reference';
import { LONG_RUN_S, estimateRun, projectRest, fasterOffer, fmtDuration, type Offer, type Projection, type ProgressSample } from './estimate';
import { usPerStep } from '@/shell/adapters';
import { analysisProgress } from './engineRun';
import { messageAndFix, summarizeEngineError, type ErrorDiag } from './engineError';
import type { AnalysisKind, AnalysisResult, Params } from './types';
import { isAutoText, type AutoStep } from './autoStep';
import { autoStepOf, resolveTran } from './autoStepDoc';
import { afterTran, planFor, registerKickCommands, takeForced, kickNextRun, asKicked, dismissKick } from './oscKickRun';
import { liveResult, liveView } from './live';
import { runPhase } from '@/state/runPhase';
import { circuitEmpty, EMPTY_RUN } from '@/state/sim';
import { wrapGuess, type WrapMemory } from './timeLeft';
import { reachedStep, applyProgress } from './runStep';
/** the plot of the run in flight and its switch (live.ts), here for the exe QA scripts (window.__bs.A) */
export { liveResult, liveView };
/** The Analysis view's CSV export writes to this file in the temp folder instead of asking with the Save dialog (exe QA scripts). */
export const csvTestPath = signal<string | null>(null);
/** The last CSV the desktop app wrote in pieces: its path, rows and the time it took (ms). */
export const csvLast = signal<{ path: string; rows: number; ms: number } | null>(null);

export const analysisKind = signal<AnalysisKind>('tran');
export const analysisParams = signal<Record<AnalysisKind, Params>>({
  tran: defaults('tran'), ac: defaults('ac'), dc: defaults('dc'), op: defaults('op'), step: defaults('step'), fft: defaults('fft'), tol: defaults('tol'), fail: defaults('fail'), derate: defaults('derate'),
  noise: defaults('noise'), pz: defaults('pz'), loop: defaults('loop'), thd: defaults('thd'), tf: defaults('tf'), sens: defaults('sens'),
});
/** The result the selected analysis tab shows: that tab's own last result (each tab keeps its own, see below). */
export const analysisResult = signal<AnalysisResult | null>(null);
/** What the shown result was run with, for the caption: kind, a few words of setup, when, how long; the circuit's
 *  parts and wires then (an edit since makes new arrays: the caption says the circuit changed). */
export interface RunInfo { kind: AnalysisKind; desc: string; at: number; ms: number; parts?: unknown; wires?: unknown }
export const lastRun = signal<RunInfo | null>(null);
/** Each analysis tab's last result and run, per document (an operating point tab never shows a DC sweep). */
export const analysisResults = signal<Partial<Record<AnalysisKind, { result: AnalysisResult; run: RunInfo | null }>>>({});
// the selected tab shows its own result
effect(() => {
  const e = analysisResults.peek()[analysisKind.value];
  batch(() => { lastRun.value = e?.run ?? null; analysisResult.value = e?.result ?? null; });
});
// a result changed in place (probes added or removed, cross-probed traces) stays that tab's
analysisResult.subscribe(r => {
  const k = analysisKind.peek(), all = analysisResults.peek(), cur = all[k];
  if (cur?.result === r || (!r && !cur)) return;
  const next = { ...all };
  if (r) next[k] = { result: r, run: cur?.run ?? lastRun.peek() }; else delete next[k];
  analysisResults.value = next;
});
function setupWords(kind: AnalysisKind, p: Params): string {
  const e = (s: string | undefined, u: string) => { const v = parseEng(s ?? ''); return isFinite(v) ? eng(v, u).replace(/⁠/g, '') : `${s} ${u}`; };
  if (kind === 'tran') return e(p.stop, 's');
  if (kind === 'ac') return `${p.source?.trim() ? `${p.source} · ` : ''}${e(p.fStart, 'Hz')} to ${e(p.fStop, 'Hz')}`;
  if (kind === 'dc') { const u = root.peek().parts.find(x => x.id === (p.source ?? '').trim())?.type.startsWith('i') ? 'A' : 'V'; return `${p.source} ${e(p.start, u)} to ${e(p.stop, u)}`; }
  if (kind === 'step') return stepWords(p);
  if (kind === 'tol') return `${p.mode === 'worst' ? 'worst case' : `${p.runs} runs, seed ${p.seed}`} of ${KIND_LABEL[(p.base as AnalysisKind) in KIND_LABEL ? (p.base as AnalysisKind) : 'tran'].toLowerCase()}`;
  if (kind === 'fft') return p.signal || 'first probe';
  if (kind === 'noise') return `${p.out} · ${p.source} · ${e(p.fStart, 'Hz')} to ${e(p.fStop, 'Hz')}`;
  if (kind === 'pz' || kind === 'tf') return `${p.out} / ${p.source}`;
  if (kind === 'sens') return `${p.output}${p.scope === 'r' ? ' · resistors' : p.scope === 'c' ? ' · capacitors' : p.scope === 'pick' && p.param?.trim() ? ` · ${p.param.trim()}` : ''}`;
  if (kind === 'thd') return `${p.signal || 'first probe'}${p.f0mode === 'given' && p.f0 ? ` · ${e(p.f0, 'Hz')}` : ''} · ${p.periods || 20} periods`;
  if (kind === 'loop') return `at ${p.at} · ${e(p.fStart, 'Hz')} to ${e(p.fStop, 'Hz')}`;
  return '';
}
export const analysisBusy = signal(false);
/** The kept reference runs (Keep as reference, up to MAX_REFS): later runs of their kind draw the shown ones dashed,
 *  each in its colour. They belong to the open circuit: a new or opened circuit clears them. */
export const references = signal<Reference[]>([]);
export function keepReference() {
  const r = analysisResult.peek(), lr = lastRun.peek();
  const when = new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  const res = addReference(references.peek(), (name, color) => referenceOf(r, `${KIND_LABEL[r?.kind ?? 'tran']}${lr?.desc ? ` ${lr.desc}` : ''}, ${when}`, name, color));
  if (!res.added) { showToast('Nothing to keep: run a transient, DC sweep or AC sweep first.', 4000); return; }
  references.value = res.refs;
  showToast(`Kept ${res.added.label} as ${res.added.name}.${res.dropped ? ` ${res.dropped.name} made room (${MAX_REFS} at most).` : ''} Later runs draw it dashed.`, 4000);
}
/** Show or hide one reference's traces. */
export function toggleReference(name: string) { references.value = references.peek().map(x => (x.name === name ? { ...x, on: !x.on } : x)); }
/** Delete one reference. */
export function dropReference(name: string) { references.value = references.peek().filter(x => x.name !== name); }
export function clearReference() { references.value = []; }
onChange(e => { if (e.kind === 'load' && references.peek().length) references.value = []; });
/** Message of the last failed run (null after a successful one). */
export const analysisError = signal<string | null>(null);
/** The Diags of the failed run behind analysisError (part, time, the convergence-aids note), when the engine gave them. */
export const analysisErrorDiags = signal<ErrorDiag[]>([]);
/** "All signals": plot every signal the run returned instead of only the probes (off by default: one trace per net
 *  and part current at once is unreadable). */
export const showAllSignals = signal(false);

/** Traces added by clicking nets / parts on the canvas while the Analysis view is shown (flat coordinates). */
export const extraProbes = signal<BscProbe[]>([]);
/** Trace name -> what to highlight on the canvas while the trace is hovered (open-sheet naming from the request). */
const traceTargets = new Map<string, { net?: string; at?: Pt; part?: string }>();

export function setParam(kind: AnalysisKind, key: string, value: string) {
  analysisParams.value = { ...analysisParams.value, [kind]: { ...analysisParams.value[kind], [key]: value } };
  saveSetup(kind);
}

/** Where each analysis setup is saved in the circuit file (doc.sim.<key>), so it opens with the circuit. */
const SIM_KEY: Record<AnalysisKind, string> = { tran: 'simulate', ac: 'ac', dc: 'dc', op: 'op', step: 'step', fft: 'fft', tol: 'tol', fail: 'failure', derate: 'derate', noise: 'noise', pz: 'pz', loop: 'loopgain', thd: 'thd', tf: 'tf', sens: 'sens' };
/** Setup fields saved as numbers (the engines read sim.simulate.stop / sim.ac.fStart ... as numbers). */
const NUMERIC = new Set(['stop', 'start', 'maxStep', 'fStart', 'fStop', 'ppd', 'step', 'points', 'from', 'runs', 'seed']);
let ownWrite = false;
/** Write a setup into the circuit (one undo step per burst of typing; the document shows as edited). Keys the file
 *  has that the setup does not know (sim.simulate.options ...) are kept; a value that is not a number yet is not. */
function saveSetup(kind: AnalysisKind) {
  if (sheetPath.peek().length) return; // the setup belongs to the root circuit, edited from a sheet it stays in memory
  const p = analysisParams.peek()[kind], prev = ((root.peek().sim as any)?.[SIM_KEY[kind]] ?? {}) as Record<string, unknown>;
  const out: Record<string, unknown> = kind === 'fail' ? failToSaved(p, prev, parseEng) : { ...prev };
  if (kind !== 'fail') for (const f of FIELDS[kind]) {
    const v = (p[f.key] ?? '').trim();
    // ppd is a whole number >= 1 for the engines (u32 in the file: "-5" made the whole circuit fail to load), as the run uses it
    if (f.key === 'maxStep' && kind === 'tran' && isAutoText(v)) delete out.maxStep;
    else if (NUMERIC.has(f.key)) { const x = parseEng(v); if (isFinite(x)) out[f.key] = f.key === 'ppd' ? Math.min(1e6, Math.max(1, Math.round(x))) : x; else if (!v) delete out[f.key]; }
    else if (f.key === 'uic') out.uic = v === 'yes';
    else if (v) out[f.key] = v; else delete out[f.key];
  }
  if (JSON.stringify(out) === JSON.stringify(prev)) return;
  ownWrite = true;
  try { applyOps({ op: 'set', id: '$doc', key: `sim.${SIM_KEY[kind]}`, value: out } as any, 'user', { merge: `analysis|${kind}`, summary: `${KIND_LABEL[kind]} setup` }); }
  finally { ownWrite = false; }
}
/** The circuit has a saved setup for `kind` (its F-key then runs it; QL-13). */
export function hasSetup(kind: AnalysisKind): boolean {
  const s = (root.peek().sim as any)?.[SIM_KEY[kind]];
  return !!s && typeof s === 'object';
}
/** Save the setup as shown (Run in the setup dialog: the next F-key runs it, even when no field was changed). */
export function keepSetup(kind: AnalysisKind) { saveSetup(kind); }
/** The setups saved in a circuit's sim block, over `base` (fields the file does not set keep their value). */
function readSetups(sim: Record<string, any> | undefined, base: Record<AnalysisKind, Params>): Record<AnalysisKind, Params> {
  const p = { ...base };
  for (const kind of Object.keys(SIM_KEY) as AnalysisKind[]) {
    const s = sim?.[SIM_KEY[kind]];
    if (!s || typeof s !== 'object') continue;
    const q = { ...p[kind] };
    // the failure block has its own key names (missionHours in hours, maxDepth ...)
    if (kind === 'fail') { p[kind] = { ...q, ...failFromSaved(s) }; continue; }
    for (const f of FIELDS[kind]) {
      const v = s[f.key];
      const t = typeof v === 'number' && isFinite(v) ? (f.unit ? engText(v) : String(v)) : typeof v === 'boolean' ? (v ? 'yes' : 'no') : typeof v === 'string' ? v : undefined;
      if (t !== undefined && (!f.options || f.options.includes(t))) q[f.key] = t;
    }
    p[kind] = q;
  }
  return p;
}

/** The run in flight, for the progress bar: elapsed time always; ngspice's own percentage and status line when
 *  the run is an accurate-mode (vendor model) Simulate in the desktop app. Null when idle. */
export interface RunStatus { startedAt: number; elapsedMs: number; percent: number | null; status: string; ngspice: boolean; pspice?: boolean;
  /** ngspice's preparation step (finding the vendor models, loading the netlist, operating point) */ prep?: D.SimPrep | null;
  /** the app packing the finished result */ wrap?: string | null; /** the engine finished at least once in this run */ engineDone?: boolean;
  /** the run time estimated before it started (s), for the time left until the progress gives a better one */
  estimate?: number; /** the furthest step shown so far in this run (runStep.ts reachedStep) */ reached?: number;
  /** the whole run time projected from the recent progress (estimate.ts projectRest), "at least" while the run slows down */
  proj?: Projection | null;
  /** seconds into the run when the wrap-up began (the engine done, or the result on its way), and when its bytes began to arrive */
  wrapAt?: number | null; recvAt?: number | null;
  /** what the last run of this circuit spent wrapping up, scaled to this run's steps (s); null when none was measured */
  wrapMeasured?: number | null; /** the pool's runs are over, the result is being put together */ poolDone?: boolean
  /** what the line says for an analysis whose engine reports no progress (AC sweep, noise, ...): runStep.ts */ noCount?: string }
/** The analyses the built-in engine runs without a progress count: the run line names them (an indeterminate bar) instead
 *  of saying "Preparing the circuit" for the whole run (HX2-3). */
const NO_COUNT: Partial<Record<AnalysisKind, string>> = { ac: 'Running the AC sweep', op: 'Finding the operating point', noise: 'Running the noise analysis', pz: 'Finding the poles and zeros', tf: 'Finding the transfer function', sens: 'Finding the sensitivities', loop: 'Running the loop-gain analysis', derate: 'Running derating' };
export const runStatus = signal<RunStatus | null>(null);

/** A transient that is going to take long, with the faster choice and what it costs. Shown without stopping the run; nothing changes
 *  until the user clicks Switch, and the default method stays trapezoidal. */
export interface RunNotice { seconds: number; early: boolean; method: string; maxStep: number; offer: Offer | null;
  /** the run is slowing down: the time is a lower bound (said "at least") */ lowerBound?: boolean }
export const runNotice = signal<RunNotice | null>(null);
/** The user answered the notice of the run in flight (Keep): the progress projection must not raise it again. Reset when a run starts. */
let noticeAnswered = false;

/** A transient that will be long or hold a lot of data, said before it starts: Run, the faster choice, or Cancel. */
export interface PreRun { seconds: number; /** from a Simulate run of this circuit (else the live view's speed, which is slower) */ measured: boolean; steps: number; maxStep: number; signals: number; probes: number;
  /** every signal at every step (bytes) */ allBytes: number;
  /** when that is over the budget: Keep less keeps every other signal as the lowest and highest value of slices this
   *  long (s); in the browser that is what Run does (the WASM engine cannot hold more), in the desktop app only on request */ slice: number | null;
  /** the desktop app keeps every signal at every step however big (null in the browser) */ desktop: boolean;
  /** memory the system can give the app now (bytes), when known */ memFree?: number | null;
  offer: Offer | null; key: string;
  /** asked for with Simulate with a start-up kick: Run (or the faster choice) kicks it, Cancel drops the request */
  kick?: boolean;
  /** the maximum step is Auto: what set it (a ring that asks for 50 000 steps says so before the run) */
  why?: string;
  /** the circuit runs in ngspice (vendor models): Keep less keeps the probed signals only, each at every step */ ngspice?: boolean;
  /** an ngspice run's count is stop / max step, a lower bound: it adds a point at every switching edge */ lowerBound?: boolean;
  /** points per step this circuit's last ngspice run made (the count above is scaled by it) */ ratio?: number;
  /** that run finished (else it stopped, and the ratio is what it was heading for then: start-up makes fewer points) */ ratioFinal?: boolean }
export const preRun = signal<PreRun | null>(null);
/** Setups the user chose Run for (this session): not asked again. */
const preRunOk = new Set<string>();
/** setups the user ran with Keep less (the probes at every step, the other signals thinned) */
const preRunThin = new Set<string>();
/** Bytes the desktop app holds for a moment per byte of result: the engine's columns, the packed reply, the page's copy. */
export const MEM_FACTOR = 3;
const preRunKey = (p: Params) => JSON.stringify([p.stop, p.maxStep, p.method, root.peek().parts.length, root.peek().wires.length]);
/** Microseconds per step a Simulate transient of a circuit took (measured after each run). The live view's cost per step is
 *  about three times a Simulate step (it also draws), so estimates use the measured one when there is one. */
const simSpeed = new Map<string, number>();
/** What the last finished run of a circuit spent wrapping up (receiving, reading, drawing), for the next run's time left */
const wrapMemory = new Map<string, WrapMemory>();
const circuitKey = () => JSON.stringify([root.peek().name, root.peek().parts.length, root.peek().wires.length]);
/** Points an ngspice transient of a circuit made (or was heading for when it stopped) per step of stop / max step: the
 *  mains flyback example makes 55 (4.95 million points where the setup gives 90,000). The pre-run count of its next run. */
const pointRatio = new Map<string, { ratio: number; /** a finished run's count (else what a run was heading for when it stopped) */ final: boolean }>();
/** The run time estimate for the transient setup: from this circuit's last Simulate run, else from the live view. An
 *  ngspice run's steps are scaled by its measured points per step, else they are a lower bound (`lowerBound`). */
function tranEstimate(p: Params) {
  p = resolveTran(p, analysisDoc().doc);
  const sim = simSpeed.get(circuitKey());
  const est = estimateRun(parseEng(p.stop), parseEng(p.maxStep), root.peek().parts.length, sim ?? usPerStep.peek());
  if (!est) return null;
  const pr = pointRatio.get(circuitKey());
  const n = preRunPoints(est.steps, needsAccurate(analysisDoc().doc), pr?.ratio);
  return { ...est, steps: n.steps, seconds: est.seconds * (n.steps / est.steps), fromRun: sim !== undefined, ngspice: n.lowerBound || n.ratio !== undefined, lowerBound: n.lowerBound, ratio: n.ratio, ratioFinal: !!pr?.final };
}

/** The pre-run notice for this transient setup, or null when the run is short and small. */
async function preRunCheck(): Promise<PreRun | null> {
  const p0 = analysisParams.peek().tran, key = preRunKey(p0);
  const p = resolveTran(p0, analysisDoc().doc), stop = parseEng(p.stop), maxStep = parseEng(p.maxStep);
  if (preRunOk.has(key)) return null;
  const est = tranEstimate(p);
  if (!est) return null;
  const map = await analysisNetMap().catch(() => null);
  const signals = (map?.netNames.length ?? 0) + analysisDoc().doc.parts.length;
  const steps = Math.ceil(est.steps), allBytes = steps * signals * 8;
  const over = steps * signals > ALL_BUDGET;
  if (!(est.seconds > LONG_RUN_S) && !over) return null;
  const why = isAutoText(p0.maxStep) ? autoStepOf(analysisDoc().doc, stop)?.reason : undefined;
  const desktop = D.isDesktop();
  const memFree = desktop && over ? await D.memoryAvailable() : null;
  return { seconds: est.seconds, measured: est.fromRun && !est.lowerBound, steps, maxStep, signals, probes: (doc.peek().probes ?? []).length + extraProbes.peek().length,
    allBytes, slice: over ? stop / thinSlices(signals) : null, desktop, memFree, offer: est.seconds > LONG_RUN_S && isFinite(maxStep) ? fasterOffer(p.method || 'trap', maxStep) : null, key, why,
    ...(est.ngspice ? { ngspice: true, lowerBound: est.lowerBound, ratio: est.ratio, ratioFinal: est.ratioFinal } : {}) };
}
/** Run: start it, and do not ask again for this setup. */
export function confirmPreRun() {
  const n = preRun.peek();
  if (!n) return;
  preRunOk.add(n.key);
  preRunThin.delete(n.key);
  preRun.value = null;
  analysisKind.value = 'tran';
  if (n.kick) kickNextRun();
  void runCurrentAnalysis();
}
/** Keep less (desktop app, a run over the budget): the probes at every step, every other signal as the lowest and
 *  highest value of each time slice; then run. This setup is not asked about again and keeps that choice. */
export function thinPreRun() {
  const n = preRun.peek();
  if (!n || n.slice == null) return;
  preRunOk.add(n.key);
  preRunThin.add(n.key);
  preRun.value = null;
  analysisKind.value = 'tran';
  if (n.kick) kickNextRun();
  void runCurrentAnalysis();
}
/** The faster choice, then run. */
export function fasterPreRun() {
  const n = preRun.peek();
  if (!n?.offer) return;
  preRun.value = null;
  setParam('tran', 'method', n.offer.method);
  setParam('tran', 'maxStep', engText(n.offer.maxStep));
  preRunOk.add(preRunKey(analysisParams.peek().tran));
  analysisKind.value = 'tran';
  if (n.kick) kickNextRun();
  void runCurrentAnalysis();
}
export function cancelPreRun() { preRun.value = null; }

/** Raise the notice for a transient projected to take `pr.total` seconds, once per run, and keep its time up to date
 *  while the run goes (it was raised once from the first seconds and never moved: the mains flyback example said
 *  "about 31 s" for a run of 639 s). */
function noteLongRun(pr: Projection) {
  if (noticeAnswered) return;
  const n = runNotice.peek();
  if (n) {
    if (n.seconds !== pr.total || n.lowerBound !== pr.lowerBound) runNotice.value = { ...n, seconds: pr.total, lowerBound: pr.lowerBound };
    return;
  }
  if (!(pr.total > LONG_RUN_S)) return;
  const p = resolveTran(analysisParams.peek().tran, analysisDoc().doc), maxStep = parseEng(p.maxStep);
  runNotice.value = { seconds: pr.total, early: true, lowerBound: pr.lowerBound, method: p.method || 'trap', maxStep, offer: isFinite(maxStep) ? fasterOffer(p.method || 'trap', maxStep) : null };
}

/** "Switch": write the faster choice into the transient setup (undoable like any Setup edit), say so, and run again. */
export async function acceptFasterRun() {
  const n = runNotice.peek();
  if (!n?.offer) return;
  runNotice.value = null;
  setParam('tran', 'method', n.offer.method);
  setParam('tran', 'maxStep', engText(n.offer.maxStep));
  showToast(`Switched this transient to Gear, maximum step ${eng(n.offer.maxStep, 's').replace(/⁠/g, '')}. Setup (F6) changes it back.`, 9000);
  await cancelAnalysis();
  for (let i = 0; i < 40 && analysisBusy.peek(); i++) await new Promise(r => setTimeout(r, 100));
  await runCurrentAnalysis();
}
/** "Keep": leave the setup as it is. */
export function keepSlowRun() {
  if (runNotice.peek()) showToast('Kept the setup as it is. The run goes on.', 3000);
  // the progress projection (every 250 ms) raised it again at once, so Keep looked like it did nothing
  noticeAnswered = true;
  runNotice.value = null;
}

/** An ngspice transient heading for a big result while it runs (runMemory.ts memoryWarning): shown in the run notice
 *  area with Stop and keep less / Keep going. The run stops by itself (E_MEMORY) when it heads over the memory limit. */
export const runMemory = signal<(MemoryWarning & { probes: number }) | null>(null);
/** The user answered the memory warning of the run in flight (Keep going): it is not raised again for this run. */
let memoryAnswered = false;
/** Keep less for this setup from now on (the probes at every step, the other signals left out for an ngspice run, thinned
 *  for a built-in one), then run it. From the memory warning (the run in flight is stopped first) or the E_MEMORY error. */
export async function keepLessRun() {
  const key = preRunKey(analysisParams.peek().tran);
  preRunOk.add(key);
  preRunThin.add(key);
  memoryAnswered = true;
  runMemory.value = null;
  analysisKind.value = 'tran';
  if (analysisBusy.peek()) {
    await stopRun(true);
    for (let i = 0; i < 100 && analysisBusy.peek(); i++) await new Promise(r => setTimeout(r, 100));
  }
  analysisError.value = null;
  await runCurrentAnalysis();
}
/** Keep going: the memory warning goes away for this run. */
export function keepGoingRun() {
  memoryAnswered = true;
  runMemory.value = null;
}

/** Bumped when another circuit is loaded (open, example, tab switch): a run started on the previous one is stale. */
let runGen = 0;

/** An empty source field takes the circuit's only (or first sensible) source; a source the user chose stays. Called when
 *  the setup opens and before a run (a circuit drawn after the setup was made starts with it empty). */
export function fillSources(kind: AnalysisKind) {
  const p = analysisParams.peek()[kind];
  if (!p) return;
  const s = sourceToFill(kind, p, analysisDoc().doc.parts);
  if (s) setParam(kind, 'source', s);
}

export async function runCurrentAnalysis() {
  const kind = analysisKind.value;
  const gen = runGen;
  // Simulate with a start-up kick asks for this run only: taken here, so a run that does not start (busy, a setup
  // problem, a pre-run notice that is cancelled) leaves no kick behind for the next plain Simulate
  const askedKick = kind === 'tran' && takeForced();
  // nothing on the schematic: nothing to simulate (the buttons, keys and menus are off then too)
  if (circuitEmpty.peek()) { showToast(EMPTY_RUN, 4000); return; }
  // never start a second run silently behind the first: say what is running and how to stop it
  if (analysisBusy.peek()) {
    const s = runStatus.peek();
    const what = s ? ` (${(s.elapsedMs / 1000).toFixed(0)} s${s.percent != null ? `, ${s.percent.toFixed(0)} %` : ''})` : '';
    showToast(`A simulation is already running${what}. Press Cancel to stop it, then Simulate again.`, 6000);
    if (viewMode.peek() === 'schematic') viewMode.value = 'split';
    return;
  }
  fillSources(kind);
  // a setup the run would refuse (or quietly replace by the engine's fallbacks) stops here, with the reason
  const problem = setupProblem(kind, analysisParams.peek()[kind], x => stepValues(x).why, q => stepRefusals(q, x => stepValues(x).why));
  if (problem) {
    batch(() => { analysisError.value = problem; analysisErrorDiags.value = []; });
    showToast(`${KIND_LABEL[kind]} not started: ${problem}`, 7000);
    if (viewMode.peek() === 'schematic') viewMode.value = 'split';
    return;
  }
  runNotice.value = null;
  runMemory.value = null;
  dismissKick();
  noticeAnswered = false;
  memoryAnswered = false;
  let estimate: number | undefined;
  // stop / max step of the transient: what an ngspice run's projected points are measured against
  let setupSteps = 0;
  if (kind === 'tran') {
    // a long run, or one that holds a lot of data, is said before it starts (time, steps, data, what is kept)
    preRun.value = null;
    const n = await preRunCheck();
    if (analysisBusy.peek()) return;
    if (n) {
      // a start-up kick asked for goes with the notice (Run kicks the run), not left set for whatever runs next
      preRun.value = askedKick ? { ...n, kick: true } : n;
      if (viewMode.peek() === 'schematic') viewMode.value = 'split';
      return;
    }
    const pt = analysisParams.peek().tran;
    const te = tranEstimate(pt);
    // an ngspice run's count before it has been measured is only a lower bound: no time left from it (its own
    // percentage gives the time left once it runs). Nor from a guess (the part count, or the live view's speed, which is
    // slower): its time is an "up to about", and the progress line said "at least 39 s left" for a run that ended 9 s
    // later (HX2-1). Only the speed of this circuit's last Simulate run gives a time left before the progress does.
    estimate = te && !te.lowerBound && te.fromRun ? te.seconds : undefined;
    const rt0 = resolveTran(pt, analysisDoc().doc);
    setupSteps = parseEng(rt0.stop) / parseEng(rt0.maxStep);
    // the user saw the estimate (or the run is short): the progress projection raises its notice only if it is long after all
    noticeAnswered = preRunOk.has(preRunKey(pt));
  }
  analysisBusy.value = true;
  analysisError.value = null;
  const startedAt = Date.now();
  // this run's id: the desktop app's progress and Cancel are of this run only, not of a run another tab (browser mode) or
  // an agent has going at the same time (HX2-5)
  const runId = 1 + Math.floor(Math.random() * 2 ** 48);
  thisRun = runId; D.setUiRun(runId);
  runStatus.value = { startedAt, elapsedMs: 0, percent: null, status: '', ngspice: false, wrapMeasured: wrapGuess(wrapMemory.get(circuitKey()), setupSteps), ...(estimate ? { estimate } : {}), ...(NO_COUNT[kind] ? { noCount: NO_COUNT[kind] } : {}) };
  let polling = false;
  let sawPool = false;
  /** the last size an ngspice transient reported (simulate_progress `memory`) */
  let memSeen: D.SimMemory | null = null;
  /** seconds into the run when memSeen came */
  let memAt = 0;
  /** the run came back with its result (else it was cancelled or stopped) */
  let finished = false;
  /** this run's progress polls: elapsed seconds against the share done, and an ngspice run's points against its share */
  const timeSeen: ProgressSample[] = [], pointsSeen: ProgressSample[] = [];
  const keptLess = kind === 'tran' && preRunThin.has(preRunKey(analysisParams.peek().tran));
  const timer = setInterval(async () => {
    if (polling || !runStatus.peek()) return;
    polling = true;
    let next: RunStatus = { ...runStatus.peek()!, elapsedMs: Date.now() - startedAt };
    if (D.isDesktop()) {
      try {
        const p = await D.simulateProgress(runId);
        // engine: "ngspice" (vendor models), "pspice" (Cadence-encrypted vendor models) or "bs-engine" (a plain
        // circuit's native transient / DC sweep)
        const eng = (p as { engine?: string }).engine;
        next = applyProgress(next, p, eng);
        if (p.busy && kind === 'tran' && eng === 'ngspice' && p.memory) {
          memSeen = p.memory;
          memAt = next.elapsedMs / 1000;
          const m = p.memory;
          if (m.projected_points && m.projected_points > 0) {
            const f = m.points / m.projected_points;
            if (f < (pointsSeen[pointsSeen.length - 1]?.f ?? 0) - 0.05) pointsSeen.length = 0;
            pointsSeen.push({ t: next.elapsedMs / 1000, f, q: m.points });
          }
        }
      } catch { /* an older desktop build without simulate_progress: elapsed time only */ }
    }
    // an ngspice transient heading for far more points than its setup gives: say so while it runs (runMemory.ts)
    // (a Keep less run is warned about only when its memory need nears the limit: the user already chose to keep less)
    // the points projected from the recent progress (a fast start-up flatters the average bs_ngspice projects with)
    const ptsProj = projectRest(pointsSeen);
    // what the run is heading for, per step of the setup: the next pre-run notice of this circuit counts with it
    if (memSeen?.projected_points && setupSteps > 0) pointRatio.set(circuitKey(), { ratio: Math.max(memSeen.projected_points, ptsProj?.total ?? 0) / setupSteps, final: false });
    const mem = kind === 'tran' && next.ngspice && memSeen ? memoryWarning(memSeen, setupSteps, keptLess ? Infinity : ALL_BUDGET, MEM_FACTOR, ptsProj) : null;
    if (mem && !memoryAnswered && runStatus.peek()) runMemory.value = { ...mem, probes: (doc.peek().probes ?? []).length + extraProbes.peek().length };
    // the run time from the recent progress, kept up to date (the progress line's time left and the run notice)
    {
      const frac = next.engineDone ? null : next.percent != null ? next.percent / 100 : analysisProgress.peek();
      if (frac != null && frac > 0 && frac < 1) {
        // a run inside the run (the Gear run after a trapezoidal one that rang) starts its share again from 0
        if (frac < (timeSeen[timeSeen.length - 1]?.f ?? 0) - 0.05) timeSeen.length = 0;
        timeSeen.push({ t: next.elapsedMs / 1000, f: frac, q: next.elapsedMs / 1000 });
      }
      const proj = projectRest(timeSeen);
      next = { ...next, proj };
      if (kind === 'tran' && proj) noteLongRun(proj);
    }
    // the worker pool's runs (the web app, steps, tolerance) end when their progress signal clears: the result is then put
    // together (a run inside the run, the Gear retry, starts the signal again and takes the line back to simulating)
    if (analysisProgress.peek() != null) sawPool = true;
    next = { ...next, poolDone: sawPool && analysisProgress.peek() == null };
    // when the wrap-up began (the engine done, or the result on its way) and when its bytes began to arrive, in run seconds
    {
      const ph = runPhase.peek(), now = next.elapsedMs / 1000;
      // (a pool run whose engine has finished, progress 1, is wrapping up too: the worker is turning the result into JS
      // values, seconds for a big one, HX2-2)
      const apDone = (analysisProgress.peek() ?? 0) >= 0.9995;
      if (next.wrapAt == null && (next.engineDone || next.poolDone || ph || apDone)) next = { ...next, wrapAt: now };
      if (next.recvAt == null && ph?.total) next = { ...next, recvAt: now };
    }
    // the furthest step shown so far: a retry inside the run does not put the line back on an earlier step (runStep)
    const ap = analysisProgress.peek();
    next = { ...next, reached: reachedStep(next, next.percent ?? (ap !== null ? ap * 100 : null), runPhase.peek()) };
    if (runStatus.peek()) runStatus.value = next;
    polling = false;
  }, 250);
  try {
    const p = analysisParams.value;
    const opts = { all: true, thin: kind === 'tran' && preRunThin.has(preRunKey(p.tran)), sweep: kind === 'step' && (p.step.base === 'ac' || p.step.base === 'dc') ? p[p.step.base] : undefined, tol: kind === 'tol' ? { ac: p.ac, dc: p.dc, op: p.op } : undefined };
    // a transient that sat still in a circuit that could oscillate gets a start-up kick (oscKickRun.ts); Simulate with
    // a start-up kick asks for one at once
    const flat = analysisDoc().doc, rt = resolveTran(p.tran, flat), ms = parseEng(rt.maxStep), stop = parseEng(rt.stop);
    const want = askedKick, forced = want ? planFor(flat, ms) : null;
    if (want && !forced) showToast('No input to kick: no transistor, op amp or gate with a free node. Ran it as it is.', 6000);
    let r = await runAnalysis(kind, p[kind], p.tran, extraProbes.value, { ...opts, ...(forced ? { kick: { plan: forced, stop } } : {}) });
    if (forced) r = asKicked(r, forced, false, true);
    else if (kind === 'tran' && gen === runGen) r = await afterTran(r, flat, ms, stop, kick => runAnalysis(kind, p[kind], p.tran, extraProbes.value, { ...opts, kick }));
    // the circuit changed while it ran: its waveforms belong to the previous circuit
    if (gen !== runGen) { showToast(`The circuit changed while the ${kindInText(kind)} ran. Its result was discarded.`, 5000); return; }
    const run: RunInfo = { kind, desc: setupWords(kind, p[kind]), at: Date.now(), ms: r.elapsedMs, parts: root.peek().parts, wires: root.peek().wires };
    // this circuit's Simulate speed, for the next estimate (every accepted step is a point of the probes)
    if (r.kind === 'tran' && r.waves.t.length > 2000 && r.elapsedMs > 200) simSpeed.set(circuitKey(), (r.elapsedMs * 1000) / r.waves.t.length);
    finished = true;
    // what wrapping up cost this time (the poll's last look at when it began; none seen: it took less than a poll)
    { const st = runStatus.peek(), at = st?.wrapAt; wrapMemory.set(circuitKey(), { s: at != null ? Math.max(0, (Date.now() - startedAt) / 1000 - at) : 0, steps: setupSteps }); }
    // the points an ngspice run really made per step of its setup (the next pre-run notice counts with it)
    if (r.kind === 'tran' && r.ngspice && setupSteps > 0 && r.waves.t.length > 1) pointRatio.set(circuitKey(), { ratio: r.waves.t.length / setupSteps, final: true });
    // the tab that ran it keeps it, also when another tab was picked meanwhile
    analysisResults.value = { ...analysisResults.peek(), [kind]: { result: r, run } };
    if (analysisKind.peek() === kind) batch(() => { lastRun.value = run; analysisResult.value = r; });
    analysisError.value = null;
    logActivity('user', `Ran ${kindInText(kind)} in ${r.elapsedMs.toFixed(0)} ms`);
    // the circuit remembers which analysis it was last run with (no undo step: Ctrl+Z after a run undid only this mark,
    // and the run dropped the redo list)
    if (!sheetPath.peek().length && (root.peek().sim as any)?.analysis !== kind) {
      ownWrite = true;
      try { applyOps({ op: 'set', id: '$doc', key: 'sim.analysis', value: kind } as any, 'user', { summary: `Analysis: ${KIND_LABEL[kind]}`, history: false, silent: true }); }
      finally { ownWrite = false; }
    }
  } catch (e) {
    const msg = (e as Error).message || String(e);
    if (gen !== runGen) { if (!/cancelled/i.test(msg)) showToast(`The ${kindInText(kind)} of the previous circuit failed: ${msg}`, 6000); }
    else if (/cancelled/i.test(msg)) {
      analysisError.value = null;
      showToast(`${KIND_LABEL[kind]} cancelled`, 3000);
      logActivity('user', `Cancelled ${kindInText(kind)} after ${((Date.now() - startedAt) / 1000).toFixed(1)} s`);
    } else {
      // engine messages name unnamed nets as N@x,y: say which net that is
      const said = prettyNetText(msg, root.peek());
      const ds: ErrorDiag[] = Array.isArray((e as { diags?: unknown })?.diags) ? (e as { diags: ErrorDiag[] }).diags : [];
      batch(() => { analysisErrorDiags.value = ds; analysisError.value = said; });
      // the toast says it in one line; the Analysis view has the cause, what to try and the full log
      const sum = summarizeEngineError(said, root.peek().parts.map(p => p.id), ds);
      // a run stopped at its memory limit: short, the box under it has the numbers and the buttons
      if (ds.some(d => d.code === 'E_MEMORY')) showToast(`${KIND_LABEL[kind]} stopped at the memory limit. The Analysis view has the ways out.`, 5000);
      else {
        const what = sum ? prettyNetText(sum.summary, root.peek()) : messageAndFix(said, ds, x => prettyNetText(x, root.peek()))[0];
        // a sentence that names the analysis itself ("Tolerance cannot run X1") stands alone, as the language packs hold it
        const label = KIND_LABEL[kind].toLowerCase(), names = what.replace(/^The /, '').toLowerCase().startsWith(label) && /^\S.* cannot run /.test(what);
        showToast(names ? what : `${KIND_LABEL[kind]} failed: ${what}`, 8000);
      }
    }
  } finally {
    clearInterval(timer);
    // an ngspice transient that was stopped (Cancel, the memory limit) still measured what a point costs in this circuit:
    // the next pre-run notice times its count with that (it said "at least about 2 min" for the flyback that takes 14 min,
    // timed by the part count)
    const ms = memSeen as D.SimMemory | null; // set in the poll's closure (TypeScript narrows it to null here)
    if (!finished && kind === 'tran' && gen === runGen && ms && ms.points > 2000 && memAt > 1) simSpeed.set(circuitKey(), (memAt * 1e6) / ms.points);
    // the plot of the run so far gives way to the result (set above) or to the error
    if (thisRun === runId) { thisRun = null; D.setUiRun(null); }
    batch(() => { liveResult.value = null; runStatus.value = null; analysisBusy.value = false; runPhase.value = null; runMemory.value = null; });
    if (runNotice.peek()) runNotice.value = null;
  }
}

/** Stop the run in flight. ngspice (accurate-mode) runs stop at once; a bs-engine run cannot be interrupted and
 *  says so instead of ignoring the click. */
export function cancelAnalysis() { return stopRun(false); }
/** The id of the Simulate run in flight (its native calls carry it, `params.runId`). */
let thisRun: number | null = null;
async function stopRun(quiet: boolean) {
  if (!analysisBusy.peek()) return;
  if (D.isDesktop()) {
    const ok = await D.simulateCancel(thisRun).catch(() => false);
    if (ok) { if (!quiet) showToast('Cancelling the simulation…', 3000); return; }
  }
  // analyses in the worker pool (WASM engine) stop by terminating their workers
  if (cancelPool()) { if (!quiet) showToast('Cancelling the simulation…', 3000); return; }
  if (!quiet) showToast('This run cannot be cancelled. It stops at the stop time.', 6000);
}

// cross-probing: canvas clicks request traces while the Analysis view is visible
/** "Pick on schematic" from the setup dialog: the next net / part click fills this field (instead of adding a trace),
 *  then the dialog comes back; Esc cancels. */
export const pickField = signal<{ kind: AnalysisKind; key: string; pick: 'source' | 'node' | 'probe' | 'break' } | null>(null);
export function startPick(kind: AnalysisKind, key: string, pick: 'source' | 'node' | 'probe' | 'break') {
  pickField.value = { kind, key, pick };
  closeDialog();
  if (viewMode.peek() === 'analysis') viewMode.value = 'split';
  showToast(`Click ${pick === 'source' ? 'a source' : pick === 'node' ? 'a net' : pick === 'break' ? 'a wire of the loop (or a 0 V source in it)' : 'a probed net or part'} on the schematic (Esc cancels).`, 6000);
}
if (typeof window !== 'undefined') window.addEventListener('keydown', e => { if (e.key === 'Escape' && pickField.peek()) { pickField.value = null; openDialog('simsetup'); } });
/** The field value a canvas click gives, or why it gives none. */
function pickedValue(pf: NonNullable<typeof pickField.value>, req: { kind: 'v' | 'i'; net?: string; at?: Pt; part?: string }): string | { why: string } {
  const d = doc.peek();
  if (pf.pick === 'source') {
    const p = req.part ? d.parts.find(x => x.id === req.part!.split('/').pop()) : undefined;
    return p && /^(vdc|vsin|vpulse|vpwl|vfunc|vsquare|idc|isin|ifunc|battery)$/.test(p.type) ? req.part! : { why: 'That is not a source: click the body of a voltage or current source.' };
  }
  if (pf.pick === 'node') return req.net ?? { why: 'Click a wire or a label to pick its net.' };
  // a loop break: a voltage source, or the wire through the clicked point in the run's (flat) document
  if (pf.pick === 'break') { const a = analysisDoc(); return breakFromClick(a.doc as any, req.part, req.at ? a.offset(req.at) : undefined); }
  const t = topology.peek(), net = req.at ? t.netOf.get(req.at[0] + ',' + req.at[1]) : undefined;
  const pr = d.probes.find(p => (req.part && p.part === req.part) || (net !== undefined && p.at && t.netOf.get(p.at[0] + ',' + p.at[1]) === net));
  return pr ? pr.label : { why: 'There is no probe there: press P and click the net first, or pick a probed one.' };
}
effect(() => { crossProbe.value = viewMode.value === 'analysis' || viewMode.value === 'split' || !!pickField.value; pickOnSchematic.value = !!pickField.value; });

function seriesNames(): string[] {
  const r = analysisResult.peek();
  if (!r) return [];
  if (r.kind === 'ac') return r.bode.series.map(s => s.name);
  if (r.kind === 'op') return r.op.rows.map(x => x.name);
  return r.waves.series.map(s => s.name);
}

probeRequest.subscribe(req => {
  if (!req) return;
  const pf = pickField.peek();
  if (pf) {
    pickField.value = null;
    const v = pickedValue(pf, req);
    if (typeof v === 'string') setParam(pf.kind, pf.key, v); else showToast(v.why, 6000);
    openDialog('simsetup');
    return;
  }
  const target = { net: req.net, at: req.at, part: req.part };
  const names = seriesNames();
  const known = [req.label, req.net ? `V(${req.net})` : '', req.part ? `I(${req.part})` : ''].find(n => n && names.includes(n));
  if (known) { traceTargets.set(known, target); showToast(`${known} is already in the plot`); return; }
  if (extraProbes.peek().some(p => p.label === req.label)) return;
  const { offset } = analysisDoc();
  const probe: BscProbe = req.kind === 'i' ? { label: req.label, kind: 'i', part: req.part } : { label: req.label, kind: 'v', at: req.at ? offset(req.at) : undefined };
  if (probe.kind === 'v' && !probe.at) { showToast(`Cannot place a trace for ${req.label}: no point on the net`); return; }
  traceTargets.set(req.label, target);
  extraProbes.value = [...extraProbes.peek(), probe];
  addTrace(probe);
});

/** Show a cross-probed trace: read from the last run when it kept every signal (no new run: an accurate-mode run can
 *  take half a minute), else run the analysis again with the trace. */
async function addTrace(probe: BscProbe) {
  const r = analysisResult.peek();
  if (r && !analysisBusy.peek()) {
    // a failed read is said (with its reason) and the run repeats with the trace instead of dropping it silently
    const got = await addTracesFromAll(r, [probe]).catch(e => { showToast(`${probe.label}: could not read it from the last run (${(e as Error)?.message || e}). Running again`, 6000); return null; });
    // a long accurate-mode run kept only the probes: a new trace needs another run (below)
    if (got && analysisResult.peek() === r && !(got.missing.length && r.limited)) {
      if (got.missing.length) showToast(`${probe.label}: this run has no signal for it`, 5000);
      else analysisResult.value = { ...got.result, missing: r.missing };
      return;
    }
    if (r.limited) showToast(`${probe.label}: the last run kept only the probed signals. Running it again with this trace`, 5000);
  }
  const k = analysisKind.peek();
  if (k === 'tran' || k === 'ac' || k === 'dc' || r?.kind === 'tran') { if (k !== 'ac' && k !== 'dc') analysisKind.value = 'tran'; runCurrentAnalysis(); }
  else showToast(`${probe.label} added. It appears in the next run`);
}

/** Longest run (ms) that is repeated at once for a trace added after it; a longer one asks first (see flagRerun). */
const QUICK_RERUN_MS = 2000;

/** The plot of a finished transient (or DC sweep) is missing traces the circuit now asks for, and the run did not save
 *  them: say which ("Not saved in this run: ...", with a Run again button) instead of leaving them out without a word.
 *  Traces whose probe is gone leave the plot. */
function flagRerun(r: AnalysisResult) {
  if (r.kind !== 'tran' && r.kind !== 'dc') return;
  const want = [...doc.peek().probes.map(p => p.label), ...extraProbes.peek().map(p => p.label)];
  const have = new Set(r.waves.series.map(s => s.name));
  const need = want.filter((l, i) => !have.has(l) && want.indexOf(l) === i);
  const series = r.waves.series.filter(s => want.includes(s.name));
  if (!need.length && series.length === r.waves.series.length && !r.rerun?.length) return;
  analysisResult.value = { ...r, waves: { ...r.waves, series }, missing: [...new Set([...(r.missing ?? []).filter(l => !r.rerun?.includes(l)), ...need])], rerun: need };
}

/** Put a net or part current on the plot of the shown run (the Analysis "+" list). Read from the run when it kept every
 *  signal; else a quick run is repeated with it, and a long one says it needs a run and offers it (Run again). Returns
 *  what happened: 'added', 'running' (a new run started), 'needs-run' (flagged, waiting for the user) or 'absent' (the
 *  run has no such signal at all: say so). */
export async function plotProbe(view: BscProbe): Promise<'added' | 'running' | 'needs-run' | 'absent'> {
  const r = analysisResult.peek();
  // `view` is a probe in the coordinates of the sheet on screen; the run takes the flat circuit's
  const { offset } = analysisDoc();
  const probe: BscProbe = { ...view, ...(view.at ? { at: offset(view.at) } : {}), ...(view.ref ? { ref: offset(view.ref) } : {}) };
  const isDoc = doc.peek().probes.some(p => p.label === probe.label);
  if (!isDoc && !extraProbes.peek().some(p => p.label === probe.label)) {
    traceTargets.set(probe.label, { at: view.at, part: view.part });
    extraProbes.value = [...extraProbes.peek(), probe];
  }
  if (!r || r.kind !== 'tran') { if (!analysisBusy.peek()) { analysisKind.value = 'tran'; runCurrentAnalysis(); } return 'running'; }
  if (r.waves.series.some(s => s.name === probe.label)) return 'added';
  const got = r.waves.all ? await addTracesFromAll(r, [probe]).catch(() => null) : null;
  if (analysisResult.peek() !== r) return 'running';
  if (got) {
    if (got.missing.length) { extraProbes.value = extraProbes.peek().filter(p => p.label !== probe.label); return 'absent'; }
    analysisResult.value = { ...got.result, missing: (r.missing ?? []).filter(l => l !== probe.label), rerun: (r.rerun ?? []).filter(l => l !== probe.label) };
    return 'added';
  }
  if (analysisBusy.peek()) return 'needs-run';
  if (r.elapsedMs < QUICK_RERUN_MS && !r.limited) { analysisKind.value = 'tran'; runCurrentAnalysis(); return 'running'; }
  flagRerun(r);
  return 'needs-run';
}

/** Take an extra trace (one added from the plot's "+" list or by Alt+click, not a probe of the circuit) off the plot and
 *  out of the next runs. False when `label` is a probe of the circuit: the plot hides it instead (view-options). */
export function dropExtraTrace(label: string): boolean {
  if (!extraProbes.peek().some(p => p.label === label)) return false;
  extraProbes.value = extraProbes.peek().filter(p => p.label !== label);
  traceTargets.delete(label);
  const r = analysisResult.peek();
  if (r && (r.kind === 'tran' || r.kind === 'dc' || r.kind === 'step' || r.kind === 'fft')) {
    analysisResult.value = { ...r, waves: { ...r.waves, series: r.waves.series.filter(s => s.name !== label) }, missing: r.missing?.filter(l => l !== label), rerun: r.rerun?.filter(l => l !== label) };
  }
  return true;
}

/** Turn "All signals" on or off: only what the plot shows changes, never a new run (every run keeps every signal, a long
 *  one as a peak-detect copy). */
export function setShowAll(on: boolean) {
  showAllSignals.value = on;
}

/** Stops watching the pointer for a hover's end. */
let hoverWatch: (() => void) | null = null;
/** How long a clicked row of the results table stays marked on the schematic. */
const MARK_MS = 3000;
// the marks belong to the circuit that was open
onChange(e => { if (e.kind === 'load') hoverTrace(null); });

/** Hovering a trace highlights its net or part on the canvas. The mark ends with the hover even when the chip goes away
 *  under the pointer (removed, hidden, another tab): no mouse-leave comes then, and the part stayed marked for good. */
export function hoverTrace(name: string | null) {
  hoverWatch?.();
  hoverWatch = null;
  markTarget(name);
  if (!name || typeof window === 'undefined') return;
  const move = (e: Event) => { if (!(e.target as Element | null)?.closest?.('.lg')) hoverTrace(null); };
  window.addEventListener('pointermove', move, true);
  hoverWatch = () => window.removeEventListener('pointermove', move, true);
}

/** A click on a row of the results table marks its net or part for a moment (as Highlight net does). Resolves when the
 *  mark is gone. */
export function markTrace(name: string, done: () => void) {
  hoverTrace(null);
  markTarget(name);
  const h = netHighlight.peek();
  setTimeout(() => { if (netHighlight.peek() === h) netHighlight.value = null; done(); }, MARK_MS);
}

function markTarget(name: string | null) {
  if (!name) { netHighlight.value = null; return; }
  const base = name.replace(/^[|∠]|[|]$/g, '').replace(/ · .*$/, '');
  const t = traceTargets.get(name) ?? traceTargets.get(base);
  if (t) { netHighlight.value = t; return; }
  // a probe of the open sheet: its point (voltage) or part (current)
  const pr = doc.peek().probes.find(p => p.label === base);
  if (pr) { netHighlight.value = pr.kind === 'i' ? { part: pr.part } : { at: pr.at }; return; }
  const m = /^V\((.+)\)$/.exec(base) ?? /^I\((.+)\)$/.exec(base);
  // an unnamed net (engine name N@x,y) is marked by its grid point
  const at = m && /^N@(-?\d+),(-?\d+)$/.exec(m[1]);
  if (at) netHighlight.value = { at: [+at[1], +at[2]] };
  else if (m) netHighlight.value = base.startsWith('I(') ? { part: m[1] } : { net: m[1] };
  else netHighlight.value = null;
}

export function clearExtraTraces() { extraProbes.value = []; traceTargets.clear(); }

/** "Remove probed traces": drops the cross-probed traces from the plot at once (no new run). */
export function removeExtraTraces() {
  const gone = new Set(extraProbes.peek().map(p => p.label));
  clearExtraTraces();
  const r = analysisResult.peek();
  if (!r) return;
  if (r.kind === 'ac') analysisResult.value = { ...r, bode: { ...r.bode, series: r.bode.series.filter(s => !gone.has(s.name)) } };
  else if (r.kind !== 'op') analysisResult.value = { ...r, waves: { ...r.waves, series: r.waves.series.filter(s => !gone.has(s.name)) } };
  else analysisResult.value = { ...r, op: { rows: r.op.rows.filter(x => !gone.has(x.name)) } };
}

/** Per-circuit defaults: the setups saved in doc.sim (simulate, ac, dc, op, step, fft; the last analysis kind in
 *  doc.sim.analysis) fill the setup when a circuit opens; what the file does not set comes from its parts. */
function docDefaults(d: { sim?: { simulate?: { stop?: number; maxStep?: number; method?: string; uic?: boolean | string }; ac?: { source?: string; fStart?: number; fStop?: number; ppd?: number; out?: string } } }): Record<AnalysisKind, Params> {
  // (the convergence aids of the operating point too: "off" in one circuit must not carry over to the next one opened)
  const p = { ...analysisParams.peek(), op: defaults('op') };
  const s = d.sim?.simulate, a = d.sim?.ac;
  const num = (v: unknown) => (typeof v === 'number' && isFinite(v) ? engText(v) : typeof v === 'string' && v ? v : undefined);
  // method (trap | gear | be) and uic (start from initial conditions: a power-up from 0 V, no operating point) too
  const method = typeof s?.method === 'string' && ['trap', 'gear', 'be'].includes(s.method) ? s.method : undefined;
  const uic = s?.uic === true || s?.uic === 'yes' ? 'yes' : undefined;
  p.tran = { ...defaults('tran'), ...(num(s?.stop) ? { stop: num(s?.stop)! } : {}), ...(num(s?.maxStep) ? { maxStep: num(s?.maxStep)! } : {}),
    ...(method ? { method } : {}), ...(uic ? { uic } : {}) };
  p.ac = { ...defaults('ac'), ...(a?.source ? { source: a.source } : {}), ...(num(a?.fStart) ? { fStart: num(a?.fStart)! } : {}), ...(num(a?.fStop) ? { fStop: num(a?.fStop)! } : {}),
    ...(num(a?.ppd) ? { ppd: num(a?.ppd)! } : {}), ...(a?.out ? { out: a.out } : {}) };
  // parameter step / sweeps / FFT name parts and probes of the open circuit, never a fixed example id
  const parts: { id: string; type: string; p?: Record<string, unknown> }[] = (d as any).parts ?? [];
  p.step = { ...defaults('step'), param: defaultStepParam(parts) };
  // the default values (100 .. 2.2k) suit a resistor; any other value is stepped around its own: half, as is, double
  const [sid, skey] = p.step.param.split('.');
  const cur = parts.find(x => x.id === sid)?.p?.[skey];
  if (skey && skey !== 'r' && typeof cur === 'number' && isFinite(cur) && cur !== 0) p.step.values = [cur / 2, cur, cur * 2].map(v => String(+v.toPrecision(4))).join(', ');
  const src = (types: string[]) => parts.find(x => types.includes(x.type))?.id;
  if (!a?.source && !parts.some(x => x.id === p.ac.source)) p.ac.source = src(['vsin', 'vfunc', 'vsquare', 'vdc', 'vpulse', 'isin', 'ifunc', 'idc', 'battery']) ?? '';
  p.dc = { ...defaults('dc') };
  if (!parts.some(x => x.id === p.dc.source)) p.dc.source = src(['vdc', 'idc', 'vsin', 'vfunc', 'vsquare', 'vpulse']) ?? '';
  // the sweep covers 0 .. twice the source's own value in 500 steps (0 .. 12 V in 10 mV for a 300 mV source was far off)
  const sp = parts.find(x => x.id === p.dc.source), sv = Number(sp?.type === 'idc' ? sp.p?.i : sp?.type === 'vdc' ? sp.p?.v : NaN);
  if (isFinite(sv) && sv !== 0) { const stop = +(2 * sv).toPrecision(2); p.dc.stop = engText(stop); p.dc.step = engText(+(stop / 500).toPrecision(1)); }
  const probes: { label: string }[] = (d as any).probes ?? [];
  p.tol = { ...defaults('tol') };
  // noise and pole-zero: the AC sweep's source, the AC output or a net named OUT / VOUT (noisePz.ts noiseDefaults)
  p.noise = noiseDefaults('noise', d as any, p.ac);
  p.pz = noiseDefaults('pz', d as any, p.ac);
  p.tf = noiseDefaults('tf', d as any, p.ac);
  p.sens = { ...defaults('sens'), output: p.tf.out };
  // loop gain: a 0 V source named like an injection point (VINJ, VLOOP), else the user marks the break
  p.loop = loopDefaults(d as any);
  p.fft = { ...defaults('fft') };
  p.fail = { ...defaults('fail') };
  if (!probes.some(x => x.label === p.fft.signal)) p.fft.signal = probes[0]?.label ?? '';
  // "Use data from" inside the run: half the transient when the default is past it
  const stop = parseEng(p.tran.stop);
  if (isFinite(stop) && parseEng(p.fft.from) >= stop * 0.5) p.fft.from = engText(+(stop / 2).toPrecision(3));
  return p;
}
function applyDocDefaults(d: Parameters<typeof docDefaults>[0], kindToo = true) {
  analysisParams.value = readSetups(d.sim as Record<string, any> | undefined, docDefaults(d));
  const k = (d.sim as any)?.analysis;
  if (kindToo && typeof k === 'string' && k in SIM_KEY) analysisKind.value = k as AnalysisKind;
}
/** "Reset tab": what a new circuit with these parts starts from, naming its own source and probes (a fixed V1 was an
 *  error in a circuit without one). */
export function resetSetup(kind: AnalysisKind) {
  const p = docDefaults({ ...root.peek(), sim: undefined })[kind];
  for (const f of FIELDS[kind]) setParam(kind, f.key, p[f.key] ?? f.def);
}
// undo / redo (or an agent) changed the saved setups: the dialog follows the circuit
let simSeen = root.peek().sim as Record<string, any> | undefined;
onChange(e => {
  const sim = e.root?.sim as Record<string, any> | undefined, was = simSeen;
  if (sim === was) return;
  simSeen = sim;
  if (e.kind === 'load' || ownWrite || !e.root) return;
  // (the last-run mark has no undo step of its own: an undo that restores an older one leaves the selected tab alone)
  if (Object.values(SIM_KEY).some(k => sim?.[k] !== was?.[k])) applyDocDefaults(e.root, false);
});
// A probe placed or deleted (P / Add to scope / Delete) while a result is on screen: the plot follows at once, read
// from the result when it kept every signal, else by running again when the last run was quick (< 2 s).
// (compared by content: an edit may copy the document, and with it the probe list)
// (what the probes read, not how they show: a probe's own name, colour, tag place or schematic value changes no trace and
// runs nothing again: engine/probeName.ts)
const probeKey = () => JSON.stringify((root.peek().probes ?? []).map(({ name: _n, color: _c, tag: _t, value: _v, ...p }) => p));
let probesSeen = probeKey();
onChange(e => {
  if (e.kind === 'load') { probesSeen = probeKey(); return; }
  const now = probeKey();
  if (now === probesSeen) return;
  probesSeen = now;
  const r = analysisResult.peek();
  if (!r || r.kind === 'op' || analysisBusy.peek()) return;
  reprobe(r, extraProbes.peek()).then(nr => {
    if (analysisResult.peek() !== r) return;
    if (nr) analysisResult.value = nr;
    else if (r.elapsedMs < 2000 && (r.kind === 'tran' || r.kind === 'step' || r.kind === 'fft')) { analysisKind.value = r.kind; runCurrentAnalysis(); }
    // a long run is not repeated behind the user's back: the plot says what it lacks and offers the run
    else flagRerun(r);
  }).catch(e => showToast(`Could not update the plot for the changed probes: ${(e as Error)?.message || e}. Run the analysis again.`, 6000));
});

/** Setup of each open document tab: switching tabs (also a 'load') brings back what was typed there, not the defaults. */
const tabParams = new Map<number, Record<AnalysisKind, Params>>();
const tabResults = new Map<number, typeof analysisResults.value>();
let paramsTab = activeDoc.peek();
onChange(e => {
  if (e.kind !== 'load') return;
  const tab = activeDoc.peek(), left = paramsTab;
  if (tab !== paramsTab) { tabParams.set(paramsTab, analysisParams.peek()); tabResults.set(paramsTab, analysisResults.peek()); }
  const kept = tab !== paramsTab ? tabParams.get(tab) : undefined;
  const results = tab !== paramsTab ? tabResults.get(tab) : undefined;
  paramsTab = tab;
  // a closed tab's setup and results go with it
  for (const id of [...tabParams.keys()]) if (!docs.peek().some(t => t.id === id)) { tabParams.delete(id); tabResults.delete(id); }
  if (kept) { tabParams.delete(tab); analysisParams.value = kept; } else applyDocDefaults(e.root ?? e.doc);
  // the results of this tab's circuit come back with it (another circuit opened here starts with none)
  tabResults.delete(tab);
  analysisResults.value = results ?? {};
  const own = analysisResults.peek()[analysisKind.peek()];
  batch(() => { lastRun.value = own?.run ?? null; analysisResult.value = own?.result ?? null; });
  clearExtraTraces();
  // a run in flight belongs to the previous circuit: stop it (ngspice / worker pool) and drop its result
  runGen++;
  if (analysisBusy.peek()) {
    // (it used to stop without a word: a long run was gone, with no result, when the user came back to the tab)
    const title = docs.peek().find(t => t.id === left)?.title;
    if (tab !== left && title) showToast(`Stopped the run of ${title}: its circuit is no longer on screen. Switch back and run again.`, 6000);
    stopRun(true);
  }
});
applyDocDefaults(root.peek());

/** The Auto maximum step of the open circuit for the transient's stop time, as the setup shows it ("Auto: 20 µs" and
 *  why). Read inside a component, it follows the circuit and the stop time. */
export function autoStepNow(): AutoStep | null {
  root.value; // (the circuit as a dependency: analysisDoc reads it without subscribing)
  return autoStepOf(analysisDoc().doc, parseEng(analysisParams.value.tran.stop ?? ''));
}
registerKickCommands(() => { analysisKind.value = 'tran'; void runCurrentAnalysis(); });
