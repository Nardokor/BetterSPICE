// Adapter between the shell and the editor / engine modules (AG4: '@/state/circuit', '@/state/sim', '@/editor').
// Panels import from here only, so engine or API changes stay a one-file change.
import { sensFilter } from '@/panels/analysis/sensResult';
import type { ViewPiece } from '@/state/trace-record';
import { signal, computed, effect, type Signal } from '@preact/signals';
import * as C from '@/state/circuit';
import { lossWants } from '@/engine/lossModel';
import * as S from '@/state/sim';
import type { BscDoc, BscPart, Diag as EDiag } from '@/engine/types';
import { logActivity, docTitle, docSaved, highlight as uiHighlight, activeTool, agentPresence, followAI, lastAuthor as uiLastAuthor, showToast, type Author } from '@/state/ui';
import type { AnalysisKind, AnalysisResult, Params, Series, Waves } from '@/panels/analysis/types';
import { synthesize, fftOf, fftUnit } from '@/panels/analysis/synthetic';
import { engineTran, engineOp, engineStep, engineFft, stepPlan, chosen, analysisProgress, analysisCount, warningNote, joinNotes, fromCutNote } from '@/panels/analysis/engineRun';
import { stepRuns, type StepRun } from '@/panels/analysis/stepRuns';
import { plotted, requestNames, ALL_BUDGET, type NetMap } from '@/panels/analysis/tranCore';
import { runCall } from '@/panels/analysis/pool';
import { pickProbes, pickBodeProbes, seriesFinder, internalVector, acLive, probeVectors, unwrapDeg } from '@/panels/analysis/probed';
import { parseEng } from './format';
import { nativeThreads, poolThreads, lastRunThreads, lastRunKind } from '@/state/threads';
import { predictorOn } from '@/state/predictor';
import * as D from '@/agent/desktop';
import { wasmAvailable, loadWasmModule, needWasm, toDiags } from '@/engine/wasm';
import { withRatings, type FmeaReportJson } from '@/panels/analysis/failure';
import { leadDiag } from '@/panels/analysis/engineError';
import { flatten, hasSheets, pathPrefix, withAuxLabels } from '@/editor/flatten';
import type { BscProbe } from '@/engine/types';
import { derateDoc, type DerateResult } from '@/panels/derate/derate';
import { probeColour, probeName } from '@/engine/probeName';
import { probeColoured } from '@/panels/analysis/probeColours';
import { runTolerance, TolError } from '@/panels/analysis/toleranceRun';
import { runNoisePz } from '@/panels/analysis/noisePz';
import { runLoop } from '@/panels/analysis/loopGain';
import { engineThd, engineThdSweeps, thdSub } from '@/panels/analysis/thdRun';
import type { MeasureDef } from '@/panels/measure/measure';
import { resolveTran } from '@/panels/analysis/autoStepDoc';
import { liveResult, liveView, LIVE_SLICES, LIVE_EVERY, type LiveResult } from '@/panels/analysis/live';
import { runPhase } from '@/state/runPhase';
import { withKick, type KickRequest } from '@/panels/analysis/oscKickRun';

function resampleTo(t: ArrayLike<number>, v: ArrayLike<number>, to: ArrayLike<number>): Float64Array {
  const out = new Float64Array(to.length);
  let j = 0;
  for (let i = 0; i < to.length; i++) {
    while (j < t.length - 2 && t[j + 1] < to[i]) j++;
    const f = (to[i] - t[j]) / ((t[j + 1] - t[j]) || 1);
    out[i] = v[j] + (v[j + 1] - v[j]) * Math.max(0, Math.min(1, f));
  }
  return out;
}

// ---------- document ----------
export type Part = BscPart;
export type Doc = BscDoc;
export type Op = C.Op;
export type Diag = EDiag;
export interface Reading { v: number; i: number; p: number }
export interface Trace { name: string; /** the probe's name to show (its own, else the automatic one: engine/probeName.ts); `name` stays the key */ shown?: string; unit: string; color: string; values: Float64Array; dt: number; /** which scope pane shows it (probe.scope, 0 = first) */ scope: number }

export const doc: Signal<Doc> = C.doc;
export const selection: Signal<string[]> = C.selection;
export const canUndo = C.canUndo;
export const canRedo = C.canRedo;
export const lastAuthor = C.lastAuthor;

export function applyOps(ops: Op[] | Op, author: Author = 'user', summary?: string) {
  return C.applyOps(ops, author, summary ? { summary } : {});
}
/** Parameter edit from a field or slider: consecutive edits of one key merge into one undo step. */
export function setParam(id: string, key: string, value: unknown, author: Author = 'user') { S.setParam(id, key, value, author); }
export function undo() { C.undo(); }
export function redo() { C.redo(); }
/** The whole circuit as .bsc text for a copy (Share > Save .bsc): modules kept in their own files inside it. A copy is
 *  not the circuit's file, so the circuit stays as it was (unsaved edits stay unsaved, its file stays its file). */
export function saveDocJson(): string { return C.serialize(C.root.peek(), true); }

// Mirror the editor's activity log into the shell's (which also holds runs, take-overs and AI presence events).
// AI-authored edits also drive the presence bar ("Following AI: <name> · <action>") until the agent goes quiet.
let presenceTimer: ReturnType<typeof setTimeout> | undefined;
function aiActive(name: string, action: string) {
  agentPresence.value = { name, action };
  clearTimeout(presenceTimer);
  presenceTimer = setTimeout(() => { if (agentPresence.peek()?.name === name) agentPresence.value = null; }, 4000);
}
C.onActivity(a => {
  logActivity(a.author as Author, a.summary, a.partIds);
  if (a.author.startsWith('ai:')) {
    aiActive(a.author.slice(3), a.summary);
    if (followAI.peek() && a.partIds.length) C.viewFocus(a.partIds);
  }
});
effect(() => { const c = C.aiCursor.value; if (c?.action) aiActive(c.name, c.action); });
// "last edited by AI" badges belong to the document that was open
C.onChange(e => { if (e.kind === 'load') uiLastAuthor.value = {}; });

effect(() => {
  const p = C.filePath.value, t = C.docs.value.find(x => x.id === C.activeDoc.value);
  // the file name once saved; before that (and for an opened example) the circuit's own name
  docTitle.value = p && !t?.example ? p.split(/[\\/]/).pop()! : C.root.value.name || 'untitled';
  docSaved.value = !C.dirty.value;
});

// ---------- document tabs (owned by the editor: circuit.docs / activeDoc / openTab / switchTab / closeTab) ----------
export const tabs = C.docs;
export const activeTab = C.activeDoc;
export function switchTab(id: number) { C.switchTab(id); }
/** Close a tab. A tab with unsaved changes closes only with force (the tab bar asks first); returns whether it closed. */
export function closeTab(id: number, force = false): boolean {
  const t = C.docs.peek().find(x => x.id === id);
  if (t?.dirty && !force) return false;
  C.closeTab(id);
  return true;
}
export function openDoc(d: Doc | object, fileName?: string, opts: { newTab?: boolean } = {}): boolean {
  // a new tab, except over the start document nobody has used: a dropped file, an import or a share link on a first
  // visit left an empty "untitled" tab beside the circuit (HX4-18, as HX4-7 for File > Open)
  if (opts.newTab && !C.isFreshStart()) return C.openTab(d, fileName ?? null) !== null;
  return C.openDoc(d, fileName ?? null);
}
/** File > New: reuses an untouched empty untitled tab, else opens "untitled 2", ... (state/circuit newTab). */
export function newDoc() { C.newTab(); }
/** Prefix for part ids inside an open child sheet ("S1/"), empty at the root. */
export const sheetPrefix = computed(() => C.sheetPath.value.map(s => s.id).join('/') + (C.sheetPath.value.length ? '/' : ''));

// ---------- simulation ----------
export const running = S.running;
export const speed = S.speed;
/** Sim time for display: follows the 10 Hz frame, never the per-frame signal. */
export const simTime = computed(() => S.frameSlow.value?.t ?? 0);
export const dt = S.dt;
export const liveMeanDt = S.liveMeanDt;
export const diags = S.diags;
/** Status-bar figures sampled twice a second (the engine updates them every frame). */
export const fps = signal(0);
export const usPerStep = signal(0);
if (typeof window !== 'undefined') setInterval(() => {
  const f = S.fps.peek(), u = Math.round(S.usPerStep.peek() * 10) / 10;
  if (f !== fps.peek()) fps.value = f;
  if (u !== usPerStep.peek()) usPerStep.value = u;
}, 500);
export const engineName = S.engineName;
export const halted = S.halted;
export const nodeCount = computed(() => C.topology.value.nNets);
export const sim = {
  play: S.play, pause: S.pause, toggle: S.toggle,
  step: () => S.step(1), reset: S.reset, setSpeed: S.setSpeed,
};
export const isError = (d: Diag) => d.severity === 'error';

/** Live V / I / P of one part from the 10 Hz frame (read inside a component to subscribe at 10 Hz). */
export function readingOf(id: string): Reading | null {
  const f = S.readoutFrame.value;
  if (!f) return null;
  const r = S.partReading(id, f);
  return r && isFinite(r.v) ? { v: r.v, i: r.i, p: r.p } : null;
}
export const frameSlow = S.frameSlow;

/** Scope traces in time order, x relative to the newest sample (0 = now). */
// The scope follows the display: at most one update per animation frame (coalesced), so the trace
// scrolls smoothly instead of jumping at ~12 Hz.
const tracesSlow = signal(S.traces.peek());
let traceRaf = 0;
S.traces.subscribe(() => {
  if (traceRaf) return;
  const flush = () => { traceRaf = 0; tracesSlow.value = S.traces.peek(); };
  traceRaf = typeof requestAnimationFrame !== 'undefined' ? requestAnimationFrame(flush) : (setTimeout(flush, 16) as unknown as number);
});
export const scope = computed(() => {
  const tr = tracesSlow.value, on = S.running.value, focus = S.scopeFocus.value;
  const rec = tr.record, tEnd = rec.newest;
  // running: the window; paused: the whole run since Restart / Clear, so the scrub and zoom-out reach t = 0
  const from = on ? tEnd - tr.window : -Infinity;
  const pieces: ViewPiece[] = [];
  let at = from;
  for (const [a, b] of focus) {
    const fa = Math.max(at, a + tEnd), fb = b + tEnd;
    if (!(fb > fa)) continue;
    if (fa > at) pieces.push({ a: at, b: fa, budget: S.VIEW_COARSE });
    pieces.push({ a: fa, b: fb, budget: S.VIEW_FOCUS });
    at = fb;
  }
  pieces.push({ a: at, b: Infinity, budget: S.VIEW_COARSE });
  const w = rec.view(pieces, tEnd);
  const dtv = w.n > 1 ? (w.x[w.n - 1] - w.x[0]) / (w.n - 1) : tr.window;
  // (a probe member marked noScope is measured, and plotted by the analyses, but the live scope leaves it out)
  const series: Trace[] = tr.probes.map((p, j): Trace | null => (p.noScope === true ? null : ({ name: p.label, shown: probeName(p), unit: S.probeUnit(p), color: probeColour(p, j), values: w.v[j] ?? new Float64Array(w.n).fill(NaN), dt: dtv, scope: Math.max(0, Math.floor(Number(p.scope) || 0)) }))).filter((t): t is Trace => t !== null);
  // x keeps the newest sample at 0 (trigger, FFT and the logic analyzer use that); tEnd is the run time to show
  return { x: w.x, series, window: tr.window, tEnd };
});

// ---------- editor ----------
export const editorReady = true;
export const editor = {
  place(type: string, variant?: string, model?: string, params?: Record<string, unknown>, extra?: Record<string, unknown>): boolean {
    activeTool.value = 'place';
    C.startPlacing(type, variant, model || params ? { ...(model ? { model } : {}), ...(params || {}) } : undefined, extra);
    return true;
  },
  highlight(parts: string[], points: [number, number][] = []) { C.highlight(parts, points); uiHighlight.value = { parts, points }; },
  focus(parts: string[]) { if (parts.length) C.viewFocus(parts); },
  zoomIn() { C.zoomIn(); },
  zoomOut() { C.zoomOut(); },
  zoomFit() { C.viewFit(); },
  // while placing, Space / Ctrl+E (and the menu and toolbar buttons) turn the part being placed, as the editor's own keys do:
  // the part just dropped is selected, and the shell's handler used to rotate that one instead of the ghost
  rotate(dir: 1 | -1 = 1) { const t = C.tool.peek(); if (t.kind === 'place') C.tool.value = { ...t, rot: (t.rot + (dir < 0 ? 3 : 1)) & 3 }; else C.rotateSelection('user', dir); },
  mirror() { const t = C.tool.peek(); if (t.kind === 'place') C.tool.value = { ...t, mirror: !t.mirror }; else C.mirrorSelection(); },
  deleteSelection() { C.deleteSelection(); },
  cut() { C.cutSelection(); },
  copy() { return C.copySelection(); },
  paste() { C.paste(); },
  hasClipboard() { return C.hasClipboard(); },
  setTool(t: string) { if (t === 'select' || t === 'wire' || t === 'probe' || t === 'label') C.setTool(t); },
  /** Probe a part's voltage; false when it has no pins or is already probed. */
  addProbe(partId: string): boolean {
    const p = C.partById(partId);
    if (!p || !p.pins.length) return false;
    if (C.doc.peek().probes.some(q => q.label === `V ${partId}`)) return false;
    S.addProbe(p.pins.length >= 2 ? { label: `V ${partId}`, kind: 'vd', at: p.pins[0], ref: p.pins[1] } : { label: `V ${partId}`, kind: 'v', at: p.pins[0] });
    return true;
  },
};
// keep the toolbar's active tool in sync with the editor's
effect(() => { activeTool.value = C.tool.value.kind; });

// ---------- analyses (Simulate button; real call goes through Tauri / WASM, AG2) ----------
/** The document analyses run on: the root, flattened when it has sheets, custom-symbol package pins tied (same as the
 *  live engine and the desktop bridge). One copy per root, so the net map cache keeps working. */
const auxDocs = new WeakMap<Doc, Doc>();
/** The circuit with its parts' ratings, part names as the analysis document has them (sheets flattened). */
function ratingSource(): Doc { const r = C.root.peek(); return hasSheets(r) ? flatten(r, true).doc : r; }

export function analysisDoc(): { doc: Doc; offset: (at: [number, number]) => [number, number] } {
  const r = C.root.peek();
  if (!hasSheets(r)) {
    let d = auxDocs.get(r);
    if (!d) { d = withAuxLabels(r); auxDocs.set(r, d); }
    return { doc: d, offset: at => at };
  }
  const f = flatten(r);
  const o = f.offsets.get(pathPrefix(C.sheetPath.peek())) ?? [0, 0];
  return { doc: f.doc, offset: at => [at[0] + o[0], at[1] + o[1]] };
}

/** `all`: also keep every signal of the run for the "All signals" view (a WASM transient then runs in full instead of
 *  computing only the probed series). `sweep`: the AC / DC tab's setup, for a parameter step that repeats that sweep. */
export interface RunOpts { all?: boolean; /** the user chose Keep less before a big transient: the probes at every step,
   *  every other signal thinned (else every signal is kept at every step) */ thin?: boolean; sweep?: Params; /** the AC / DC / operating point tabs' setups, for a tolerance analysis that repeats one of them */ tol?: { ac: Params; dc: Params; op: Params };
  /** a start-up kick for a balanced oscillator (panels/analysis/oscKickRun.ts) */ kick?: KickRequest }

/** Run an analysis on the open circuit. The result's plotted series are the circuit's probes plus `extra` (traces
 *  cross-probed from the Analysis view), never every net at once; `waves.all` / `bode.all` keep the full set when
 *  the engine returned it, `missing` names probes the result has no signal for. */
export async function runAnalysis(kind: AnalysisKind, params: Params, tran: Params = params, extra: BscProbe[] = [], opts: RunOpts = {}): Promise<AnalysisResult> {
  runThreads = 1;
  // an Auto maximum step (empty or "auto") becomes the circuit's own value (panels/analysis/autoStepDoc.ts)
  const flat = analysisDoc().doc;
  tran = resolveTran(tran, flat);
  if (kind === 'tran') params = resolveTran(params, flat);
  const r = withProbeColours(ascendingX(await runAnalysisOn(kind, params, tran, extra, opts)));
  lastRunKind.value = kind;
  lastRunThreads.value = runThreads;
  return r;
}

/** A probed trace takes its probe's colour, the one on the schematic's tag and in the scope (the probe's own, else its
 *  place in the engine's probe list): in every analysis (transient, DC, AC / Bode both panes, FFT, parameter step).
 *  The Analysis view otherwise colours by the order of the traces in each pane, so `I R1` could be blue there and green
 *  on its tag. A parameter step draws every value of a probe in the probe's colour, later values a shade lighter toward
 *  the background (Series.shade). A colour the user set in the view still wins (the view applies it on top); signals
 *  that are no probe (`all`, cross-probed traces) keep the view's order colours. */
export function withProbeColours(r: AnalysisResult): AnalysisResult {
  if (r.kind === 'op') return r;
  const live = S.traces.peek().probes;
  return probeColoured(r, live.length ? live : analysisDoc().doc.probes);
}

/** The probes as the views know them: the engine's list (the whole design, root first), else the open sheet's. Changes
 *  only when a probe does (added, removed, named, coloured), not with every sample. */
export const traceProbes = computed(() => { const l = S.traces.value.probes; return l.length ? l : C.root.value.probes; });

export { probeColoured };

/** A DC sweep with a negative step (5 V down to 0 V) comes back with x descending; the plot, its zoom, cursors and
 *  statistics search x as an ascending axis (binary search), so they drew nothing. The samples are put in ascending x
 *  order (each value stays with its x). */
export function ascendingX(r: AnalysisResult): AnalysisResult {
  if (r.kind !== 'dc' && r.kind !== 'step') return r;
  const t = r.waves.t, n = t.length;
  if (n < 2 || !(Number(t[0]) > Number(t[n - 1]))) return r;
  const rev = <T extends ArrayLike<number>>(v: T): T => (Array.isArray(v) ? [...v].reverse() : (v as unknown as Float64Array).slice().reverse()) as unknown as T;
  const flip = (list: Series[] | undefined) => list?.map(s => (s.values.length === n ? { ...s, values: rev(s.values) } : s));
  return { ...r, waves: { ...r.waves, t: rev(t), series: flip(r.waves.series)!, ...(r.waves.all ? { all: flip(r.waves.all) } : {}) } };
}

/** Threads the run in progress uses (a parameter step's values side by side; one transient is one thread). */
let runThreads = 1;

async function runAnalysisOn(kind: AnalysisKind, params: Params, tran: Params, extra: BscProbe[], opts: RunOpts): Promise<AnalysisResult> {
  await new Promise(r => setTimeout(r, 0));
  const d = withKick(analysisDoc().doc, opts.kick);
  const n = (s: string | undefined, def: number) => { const v = parseEng(s ?? ''); return isFinite(v) ? v : def; };
  // a stop time of 0 or less gets its own message from the transient core ("Simulate for" must be greater than zero)
  if (kind === 'tran' && n(params.stop, 0.2) > 0 && n(params.start, 0) >= n(params.stop, 0.2)) throw new Error('"Start saving at" must be earlier than the stop time, or nothing is kept. Fix it in the setup (F6).');
  const probes = plotted(d, extra);
  if (kind === 'tol') return engineTolerance(d, params, tran, extra, probes, opts.tol);
  if (kind === 'fail') return engineFailure(d, params, tran);
  if (kind === 'derate') return derating(d, params, tran);
  if (kind === 'noise' || kind === 'pz' || kind === 'tf') return noisePz(kind, params, d);
  if (kind === 'sens') return sensitivity(params, d);
  if (kind === 'loop') return loopGain(params, d);
  if (kind === 'thd') return (thdSub.value === 'Sweeps' ? engineThdSweeps : engineThd)(d, params, tran, extra);
  // the native engine keeps every net and current at every step (packed.rs sends the columns as they are, gigabytes
  // too). Only when the user chose Keep less before a big run does the WASM pool run it, with the probes at every step
  // and the other signals as the lowest and highest value of each time slice
  const huge = async () => {
    if (kind !== 'tran' || needsAccurate(d) || !opts.thin) return false;
    const map = await netMapOf(d);
    return Math.ceil(n(params.stop, 0.2) / n(params.maxStep, 1e-6)) * ((map?.netNames.length ?? 0) + d.parts.length) > ALL_BUDGET;
  };
  // PSpice not available for parts with Cadence-encrypted models: the run below uses their fitted behavioural models
  let fallback: string | undefined;
  if (D.isDesktop() && (kind === 'tran' || kind === 'op' || kind === 'ac' || kind === 'dc') && !(await huge())) try {
    const r = await withProbes(await nativeAnalysis(kind, params, d, probes, undefined, !opts.thin, kind === 'tran', !!opts.thin), d, probes, params);
    // a probe the native bs-engine run has no series for (a pin current of a multi-pin part) runs again in the
    // analysis pool on the same circuit; never for an ngspice (vendor model) run, whose models the pool lacks
    if (r.kind === 'tran' && !r.ngspice && r.missing?.length) {
      const missing = probes.filter(p => r.missing!.includes(p.label));
      const j = await engineTran(d, n(params.stop, 0.2), n(params.maxStep, 1e-6), n(params.start, 0), missing, true);
      for (const s of j.series) if (s.values.some(v => isFinite(v))) r.waves.series.push({ ...s, values: resampleTo(j.t, s.values, r.waves.t) });
      r.missing = r.missing.filter(l => !r.waves.series.some(s => s.name === l));
    }
    // "Start saving at": the native engines return the run from t = 0
    if (r.kind === 'tran' && n(params.start, 0) > 0) r.waves = sliceFrom(r.waves, n(params.start, 0));
    return withSetupNote(r, kind, params);
  } catch (e) {
    if (!(e instanceof PspiceMissing)) throw e;
    fallback = e.message;
  }
  const r = await builtInAnalysis(kind, params, tran, extra, opts, d, probes, n);
  return fallback ? { ...r, note: joinNotes(fallback, r.note) } : r;
}

/** Loop gain: the desktop app's native engine (ngspice for a circuit with vendor models), else bs-engine in the WASM
 *  pool. Errors carry the engine's message and fix. */
async function loopGain(params: Params, d: Doc): Promise<AnalysisResult> {
  const desk = D.isDesktop();
  if (!desk && !wasmAvailable()) throw new Error('The loop-gain analysis needs the WASM engine (ui/src/engine/wasm/pkg). Rebuild it with scripts/build-wasm.ps1.');
  const json = JSON.stringify(d);
  try {
    return await runLoop(params, json, (call, args) => runCall(call, args), desk ? (k, args) => D.simulate(json, k, withRunId(args)) : null);
  } catch (e) {
    if (/cancelled/i.test((e as Error)?.message ?? '')) throw e;
    const ds: { message: string; fix?: string; severity?: string }[] | null = Array.isArray(e) ? e : Array.isArray((e as { diags?: unknown })?.diags) ? (e as { diags: { message: string; fix?: string; severity?: string }[] }).diags : null;
    const x = ds ? leadDiag(ds) : undefined;
    throw ds ? Object.assign(new Error(x ? `${x.message}${x.fix ? ' ' + x.fix : ''}` : 'The engine failed.'), { diags: ds }) : e;
  }
}

/** Noise / pole-zero: the desktop app's native engine (ngspice for a circuit with vendor models, whose noise sources
 *  live in the vendor subcircuits), else bs-engine in the WASM pool. Errors carry the engine's message and fix. */
async function noisePz(kind: 'noise' | 'pz' | 'tf', params: Params, d: Doc): Promise<AnalysisResult> {
  const desk = D.isDesktop();
  if (!desk && !wasmAvailable()) throw new Error('The noise and pole-zero analyses need the WASM engine (ui/src/engine/wasm/pkg). Rebuild it with scripts/build-wasm.ps1.');
  const json = JSON.stringify(d);
  const words = (ds: { message: string; fix?: string; severity?: string }[]) => { const x = leadDiag(ds); return x ? `${x.message}${x.fix ? ' ' + x.fix : ''}` : 'The engine failed.'; };
  try {
    return await runNoisePz(kind, params, d, json, (call, args) => runCall(call, args),
      desk ? (k, args) => D.simulate(json, k, withRunId(args)) : null);
  } catch (e) {
    if (/cancelled/i.test((e as Error)?.message ?? '')) throw e;
    const ds: { message: string; fix?: string }[] | null = Array.isArray(e) ? e : Array.isArray((e as { diags?: unknown })?.diags) ? (e as { diags: { message: string; fix?: string }[] }).diags : null;
    throw ds ? Object.assign(new Error(words(ds)), { diags: ds }) : e;
  }
}

/** Sensitivity (.sens): the desktop app's native engine, else bs-engine in the WASM pool. `param` is the parts filter. */
async function sensitivity(p: Params, d: Doc): Promise<AnalysisResult> {
  const t0 = performance.now();
  const output = (p.output ?? '').trim();
  if (!output) throw new Error('The sensitivity analysis needs an output net. Name it in Setup (F6).');
  const filter = sensFilter(p, d.parts);
  const json = JSON.stringify(d);
  const words = (ds: { message: string; fix?: string; severity?: string }[]) => { const x = leadDiag(ds); return x ? `${x.message}${x.fix ? ' ' + x.fix : ''}` : 'The engine failed.'; };
  try {
    const r = D.isDesktop() ? await D.simulate(json, 'sens', withRunId({ output, ...(filter.length ? { param: filter } : {}) })) : await runCall('sens', [json, output, JSON.stringify(filter)]);
    const sens = typeof r === 'string' ? JSON.parse(r) : r;
    return { kind: 'sens', waves: { t: new Float64Array(0), series: [] }, sens, elapsedMs: performance.now() - t0 };
  } catch (e) {
    if (/cancelled/i.test((e as Error)?.message ?? '')) throw e;
    const ds: { message: string; fix?: string }[] | null = Array.isArray(e) ? e : Array.isArray((e as { diags?: unknown })?.diags) ? (e as { diags: { message: string; fix?: string }[] }).diags : null;
    throw ds ? Object.assign(new Error(words(ds)), { diags: ds }) : e;
  }
}

/** Measurements an agent's `tolerance` call passed in, used instead of the circuit's saved ones for that one run. */
let measureOverride: MeasureDef[] | null = null;
export const setMeasureOverride = (m: MeasureDef[] | null) => { measureOverride = m; };

/** Tolerance analysis on the built-in engine (the WASM pool, like a parameter step: a circuit with vendor models runs with their
 *  fitted models). The runs of the chosen analysis come from toleranceRun.ts; the AC, DC and operating-point runs are made here. */
/** The failure estimate: the engine's FMEA over the circuit's saved measurements, with the mission time, temperature,
 *  cascade depth and rate spread of the setup. */
async function engineFailure(d: Doc, p: Params, tran: Params): Promise<AnalysisResult> {
  const t0 = performance.now();
  const n = (s: string | undefined, def: number) => { const v = parseEng(s ?? ''); return isFinite(v) ? v : def; };
  const saved = (measureOverride ?? (C.root.peek().measurements as MeasureDef[] | undefined) ?? []).filter(m => m && typeof m.name === 'string' && typeof m.kind === 'string');
  if (!saved.length) throw new Error('The failure estimate needs a measurement with limits. Add one in Measurements, then run it again.');
  const w = await needWasm('The failure estimate');
  if (typeof w.fmea !== 'function') throw new Error('This build has no failure estimate engine yet. Use bspice app fmea for now.');
  const temp = (p.temp ?? '').trim();
  const opts = {
    base: p.base === 'tran' ? { tran: { stop: n(tran.stop, 0.2), maxStep: n(tran.maxStep, 1e-6) } } : 'op',
    missionHours: n(p.years, 10) * (p.yunit === 'hours' ? 1 : 8760), temperature: temp ? n(temp, NaN) : null,
    maxDepth: p.cascades === 'off' ? 0 : null, rateSpread: Math.max(1, n(p.spread, 1.2)), failsAt: n(p.failsAt, 1),
    // the declared reliability structure of the saved setup, as the report uses it
    structure: ((d as any).sim?.failure?.structure ?? null),
  };
  // the cascades and the no-rating list read the parts' ratings, which the engine document leaves out
  const rated = withRatings(d, ratingSource());
  const fmea = JSON.parse(w.fmea(JSON.stringify(rated), JSON.stringify(opts), JSON.stringify(saved))) as FmeaReportJson;
  return { kind: 'fail', waves: { t: new Float64Array(0), series: [] }, fmea, elapsedMs: performance.now() - t0 };
}

/** Derating: the desktop command derate_circuit (the same rows as bspice derate) over the setup's window, at the
 *  temperature around the parts when one is set. */
async function derating(d: Doc, p: Params, tran: Params): Promise<AnalysisResult> {
  if (!D.isDesktop()) throw new Error('Derating runs in the desktop app.');
  const t0 = performance.now();
  const num = (s: string | undefined) => { const t = (s ?? '').trim(); const v = t ? parseEng(t) : NaN; return isFinite(v) ? v : undefined; };
  const temp = num(p.temp);
  const doc = derateDoc(d, ratingSource(), temp);
  const params: Record<string, number> = { limit: num(p.limit) ?? 80 };
  const stop = num(p.stop) ?? num(tran.stop), step = num(tran.maxStep), start = num(p.start);
  if (stop !== undefined) params.stop = stop;
  if (step !== undefined) params.maxStep = step;
  if (start !== undefined && start > 0) params.start = start;
  const { invoke } = await import('@tauri-apps/api/core');
  let derate: DerateResult;
  try { derate = await invoke<DerateResult>('derate_circuit', { json: JSON.stringify(doc), path: C.filePath.peek() ?? undefined, params }); }
  catch (e) { throw new Error(Array.isArray(e) ? e.map((x: any) => x?.message ?? String(x)).join(' ') : String(e)); }
  return { kind: 'derate', waves: { t: new Float64Array(0), series: [] }, derate: { ...derate, temp: temp ?? null }, elapsedMs: performance.now() - t0 };
}

async function engineTolerance(d: Doc, p: Params, tran: Params, extra: BscProbe[], probes: BscProbe[], setups?: { ac: Params; dc: Params; op: Params }): Promise<AnalysisResult> {
  const t0 = performance.now();
  const n = (s: string | undefined, def: number) => { const v = parseEng(s ?? ''); return isFinite(v) ? v : def; };
  const base = (['tran', 'ac', 'dc', 'op'] as const).find(b => b === p.base) ?? 'tran';
  const sp = base === 'ac' ? setups?.ac : base === 'dc' ? setups?.dc : setups?.op;
  const saved = (measureOverride ?? (C.root.peek().measurements as MeasureDef[] | undefined) ?? []).filter(m => m && typeof m.name === 'string' && typeof m.kind === 'string');
  analysisProgress.value = 0; analysisCount.value = null;
  try {
    const tol = await runTolerance({
      doc: d, extra, saved,
      setup: { base, mode: p.mode === 'worst' ? 'worst' : 'mc', n: Math.round(n(p.runs, 200)), seed: Math.max(0, Math.round(n(p.seed, 1))), metric: (p.metric ?? '').trim() },
      tran: { stop: n(tran.stop, 0.2), maxStep: n(tran.maxStep, 1e-6), start: n(tran.start, 0) },
      progress: x => { analysisProgress.value = x; },
      count: (n, of) => { analysisCount.value = { n, of, what: 'run' }; },
      sweepMany: async (docs, limit, each) => {
        const params = sp ?? {};
        return inParallel(docs, limit, async dv => {
          try {
            const r = base === 'op' ? await engineOp(dv) : await wasmSweep(base as 'ac' | 'dc', params, dv, probes);
            if (!r) return { error: 'The WASM engine is not loaded.' };
            return base === 'op' ? r : await withProbes(r, d, probes, params);
          } catch (e) {
            const msg = (e as Error)?.message ?? String(e);
            if (/cancelled/i.test(msg)) throw e;
            return { error: msg };
          }
        }, k => each(k));
      },
    });
    runThreads = Math.min(poolThreads(), 6);
    return { kind: 'tol', waves: { t: new Float64Array(0), series: [] }, tol, elapsedMs: performance.now() - t0 };
  } catch (e) {
    throw e instanceof TolError ? Object.assign(new Error(e.message), { diags: e.diags }) : e;
  } finally { analysisProgress.value = null; analysisCount.value = null; }
}

/** The built-in engine's run of an analysis (WASM pool / live engine; Cadence-encrypted parts use their fitted models). */
async function builtInAnalysis(kind: AnalysisKind, params: Params, tran: Params, extra: BscProbe[], opts: RunOpts, d: Doc, probes: BscProbe[], n: (s: string | undefined, def: number) => number): Promise<AnalysisResult> {
  switch (kind) {
    case 'tran': {
      const t0 = performance.now();
      const r = await engineTran(d, n(params.stop, 0.2), n(params.maxStep, 1e-6), n(params.start, 0), extra, false, !!opts.all);
      const missing = r.series.filter(s => !s.values.some(v => isFinite(v))).map(s => s.name);
      const note = joinNotes(r.note, warningNote(r.diags));
      return withSetupNote({ kind, waves: { t: r.t, xUnit: 's', series: r.series.filter(s => !missing.includes(s.name)), all: r.all, ...(r.allT ? { allT: r.allT } : {}) }, elapsedMs: performance.now() - t0, ...(missing.length ? { missing } : {}), ...(note ? { note } : {}) }, kind, params);
    }
    case 'op': {
      const r = await withProbes(await engineOp(d), d, extra, params);
      // bs-engine always uses its own convergence aids
      const off = [params.gmin === 'off' ? 'gmin stepping' : '', params.srcStep === 'off' ? 'source stepping' : ''].filter(Boolean);
      return off.length ? { ...r, note: `Turning ${off.join(' and ')} off applies to accurate-mode (ngspice) runs only. The built-in engine uses them when it needs to.` } : r;
    }
    case 'step':
      if (params.base === 'ac' || params.base === 'dc') return stepSweep(params.base, d, params, probes, opts.sweep ?? {});
      if (params.base === 'op') return stepOp(d, params, probes);
      return accurateDesktop(d) ? orFitted(() => stepNative(d, params, tran, probes), () => poolStep(d, params, tran, extra)) : poolStep(d, params, tran, extra);
    case 'fft': return accurateDesktop(d) ? orFitted(() => fftNative(d, params, tran, probes), () => engineFft(d, params, tran, extra)) : engineFft(d, params, tran, extra);
    case 'ac': case 'dc': {
      // a DC sweep reports the share of its points done (the progress line had said "Preparing the circuit" for the
      // whole of a 7 s sweep, HX2-3); an AC sweep has no count
      let r: AnalysisResult | null;
      try { r = await wasmSweep(kind, params, d, probes, kind === 'dc' ? x => { analysisProgress.value = x; } : undefined); }
      finally { if (kind === 'dc') analysisProgress.value = null; }
      return r ? withProbes(r, d, probes, params) : ({ ...synthesize(kind, params), synthetic: true } as AnalysisResult);
    }
    default: return { ...synthesize(kind, params), synthetic: true } as AnalysisResult;
  }
}

/** Parameter step (or temperature step, corners) of a transient in the analysis worker pool (WASM, one worker per run
 *  up to the Threads setting). */
async function poolStep(d: Doc, params: Params, tran: Params, extra: BscProbe[]): Promise<AnalysisResult> {
  const runs = stepRuns(d, params, stepPlan);
  runThreads = Math.max(1, Math.min(runs.length, poolThreads()));
  return engineStep(runs, params, tran, extra);
}

/** Simulate needed PSpice (Cadence-encrypted vendor models) and it is not installed: the message says which parts, why,
 *  that their fitted behavioural models are used instead (approximate) and how to enable PSpice on this OS. The
 *  backend's Diag (E_PSPICE_MISSING) stays in Diagnostics as a warning with the same steps as its fix. */
class PspiceMissing extends Error {}
/** The native (PSpice) run, or the built-in run with fitted models when PSpice is missing, with the reason as note. */
async function orFitted(native: () => Promise<AnalysisResult>, fitted: () => Promise<AnalysisResult>): Promise<AnalysisResult> {
  try { return await native(); }
  catch (e) {
    if (!(e instanceof PspiceMissing)) throw e;
    const r = await fitted();
    return { ...r, note: joinNotes(e.message, r.note) };
  }
}

/** Parts with vendor models (as Rust bs_models::accurate::needs_accurate): the desktop app runs such a circuit in
 *  ngspice with the vendor definitions, which the WASM engine does not have. */
export function needsAccurate(d: Doc): boolean {
  return d.parts.some(p => {
    const q = (p.p ?? {}) as Record<string, unknown>;
    const s = (k: string) => typeof q[k] === 'string' && q[k] !== '';
    // a part with its loss model on is an ideal switch, whatever model it carries
    return ((s('model') && ('lib' in q || 'modelId' in q)) || s('modelId')) && !lossWants(p) || p.type === 'subckt';
  });
}
/** In the desktop app a parameter step / FFT of a vendor-model circuit runs the same ngspice transient as Simulate
 *  (the WASM pool would silently use the built-in approximations of those parts). */
const accurateDesktop = (d: Doc) => D.isDesktop() && needsAccurate(d);

/** `jobs.map(run)` with at most `limit` running at once; results in job order, the first error rejects. `done` is not
 *  called once a job has failed: the runs still in flight when the error came finish later, and their progress would
 *  put "Running · 67 %" back next to the error after the caller cleared it. */
async function inParallel<T, R>(jobs: T[], limit: number, run: (j: T, k: number) => Promise<R>, done: (n: number) => void = () => {}): Promise<R[]> {
  const out: R[] = new Array(jobs.length);
  let next = 0, finished = 0, failed = false;
  const lane = async () => {
    while (next < jobs.length && !failed) {
      const k = next++;
      try { out[k] = await run(jobs[k], k); } catch (e) { failed = true; throw e; }
      if (!failed) done(++finished);
    }
  };
  await Promise.all(Array.from({ length: Math.max(1, Math.min(limit, jobs.length)) }, lane));
  return out;
}

/** One value of a parameter step in the native engine: its group (`simulate_cancel_group`) and whether the step has
 *  already failed. */
interface NativeRun { group: number; over: boolean }
let nextRunGroup = 0;

/** Parameter step of a transient in the desktop app's native engine (ngspice for vendor models): the values run side
 *  by side, up to the Threads setting at once (each extra ngspice run goes to a worker process, bs_ngspice pool;
 *  PSpice runs take turns); every probe (or the chosen one) once per value, in value order. */
async function stepNative(d: Doc, p: Params, tran: Params, probes: BscProbe[]): Promise<AnalysisResult> {
  const t0 = performance.now();
  const plan = stepRuns(d, p, stepPlan);
  let tRef: Waves['t'] | null = null;
  const series: Series[] = [];
  const lanes = Math.min(plan.length, nativeThreads());
  // the values stand or fall together: the first failure stops the ones still running or waiting (their processes
  // too), and what they report afterwards must not replace its error in Diagnostics
  const run: NativeRun = { group: Date.now() * 1024 + (nextRunGroup++ % 1024), over: false };
  try {
    analysisProgress.value = 0; analysisCount.value = null;
    const runs = await inParallel(plan, lanes, async (sr: StepRun) => {
      return withProbes(await nativeAnalysis('tran', tran, sr.doc, probes, run, false), sr.doc, probes, {});
    }, n => { analysisProgress.value = n / plan.length; analysisCount.value = { n, of: plan.length, what: 'value' }; }).catch(e => {
      run.over = true;
      D.simulateCancelGroup(run.group).catch(() => { /* an older desktop build: they run to their end */ });
      throw e;
    });
    runThreads = lanes;
    runs.forEach((r, k) => {
      if (r.kind !== 'tran') return;
      const w = r.waves;
      if (!tRef) tRef = w.t;
      for (const s of chosen(w.series, p.signal)) series.push({ ...s, name: `${s.name} · ${plan[k].label}`, values: w.t.length === tRef.length ? s.values : resampleTo(w.t, s.values, tRef) });
    });
  } finally { analysisProgress.value = null; analysisCount.value = null; }
  return { kind: 'step', ngspice: true, waves: { t: tRef ?? new Float64Array(0), xUnit: 's', series }, elapsedMs: performance.now() - t0 };
}

/** FFT of a probe from the desktop app's native transient (ngspice for vendor models). */
async function fftNative(d: Doc, p: Params, tran: Params, probes: BscProbe[]): Promise<AnalysisResult> {
  const t0 = performance.now();
  if (!probes.length) return { kind: 'fft', waves: { t: new Float64Array(0), xUnit: 'Hz', xLog: true, series: [] }, elapsedMs: 0 };
  const r = await withProbes(await nativeAnalysis('tran', tran, d, probes, undefined, false), d, probes, {});
  if (r.kind !== 'tran') throw new Error('The transient for the FFT returned no waveform.');
  const stop = parseEng(tran.stop ?? ''), from0 = parseEng(p.from ?? '');
  const end = isFinite(stop) ? stop : Number(r.waves.t[r.waves.t.length - 1]);
  const from = Math.min(isFinite(from0) ? from0 : 0.1, end * 0.5);
  const cut = fromCutNote(isFinite(from0) ? from0 : 0.1, from, end);
  const s = p.signal?.trim() ? chosen(r.waves.series, p.signal)[0] : r.waves.series[0];
  if (!s) throw new Error(`No signal for ${probes[0].label} in the transient${r.missing?.length ? ` (missing: ${r.missing.join(', ')})` : ''}.`);
  const t = r.waves.t, i0 = Math.max(0, Array.prototype.findIndex.call(t, (x: number) => x + 1e-15 >= from));
  if (t.length - i0 < 16) throw new Error('Not enough data for an FFT: use a longer stop time or an earlier "Use data from".');
  const w = fftOf(Array.prototype.slice.call(t, i0), Array.prototype.slice.call(s.values, i0), p.window || 'hann', Math.max(16, parseEng(p.points ?? '') || 65536));
  w.series[0].name = `|${s.name}|`;
  w.series[0].unit = fftUnit(s.unit);
  return { kind: 'fft', ngspice: true, waves: w, elapsedMs: performance.now() - t0, ...(cut ? { note: cut } : {}) };
}

/** One AC / DC sweep for a parameter step: native (ngspice) for a vendor-model circuit in the desktop app, else WASM. */
async function sweepOnce(kind: 'ac' | 'dc', p: Params, d: Doc, probes: BscProbe[]): Promise<AnalysisResult | null> {
  return accurateDesktop(d) ? orFitted(() => nativeAnalysis(kind, p, d, probes, undefined, false), async () => (await wasmSweep(kind, p, d, probes)) ?? ({ ...synthesize(kind, p), synthetic: true } as AnalysisResult)) : wasmSweep(kind, p, d, probes);
}

/** The waveforms from time `start` on. */
function sliceFrom(w: Waves, start: number): Waves {
  const i0 = Math.max(0, Array.prototype.findIndex.call(w.t, (x: number) => x + 1e-15 >= start));
  // a typed array is cut as a view (no copy of a long run)
  const cut = (v: Series['values']): Float64Array => (v instanceof Float64Array ? v.subarray(i0) : Float64Array.from(Array.prototype.slice.call(v, i0) as number[]));
  const sl = (s: Series) => ({ ...s, values: cut(s.values) });
  return { ...w, t: cut(w.t), series: w.series.map(sl), all: w.all?.map(sl) };
}

/** The built-in engine starts from the ic values in the circuit and has no switch for "start from initial conditions"
 *  (only ngspice runs take it): say so instead of ignoring it. The setup's integration method is used by every engine. */
function withSetupNote(r: AnalysisResult, kind: AnalysisKind, p: Params): AnalysisResult {
  if (kind !== 'tran' || r.ngspice || (p.uic || 'no').toLowerCase() !== 'yes') return r;
  return { ...r, note: (r.note ? r.note + ' ' : '') + '"Start from initial conditions" applies only to ngspice runs.' };
}

/** Parameter step (or temperature step, corners) over an AC or DC sweep (the sweep's own setup): every probe once per
 *  run. The runs go side by side, up to the Threads setting (the WASM pool, or the desktop app's native engine). */
async function stepSweep(base: 'ac' | 'dc', d: Doc, p: Params, probes: BscProbe[], sweep: Params): Promise<AnalysisResult> {
  const t0 = performance.now();
  const plan = stepRuns(d, p, stepPlan);
  const lanes = Math.max(1, Math.min(plan.length, accurateDesktop(d) ? nativeThreads() : poolThreads()));
  let runs: AnalysisResult[];
  try {
    analysisProgress.value = 0; analysisCount.value = null;
    runs = await inParallel(plan, lanes, async (sr: StepRun) => {
      const r = await sweepOnce(base, sweep, sr.doc, probes);
      if (!r) throw new Error('A parameter step over an AC / DC sweep needs the WASM engine (ui/src/engine/wasm/pkg). Rebuild it with scripts/build-wasm.ps1.');
      return withProbes(r, sr.doc, probes, sweep);
    }, n => { analysisProgress.value = n / plan.length; analysisCount.value = { n, of: plan.length, what: 'value' }; });
    runThreads = lanes;
  } finally { analysisProgress.value = null; analysisCount.value = null; }
  const tag = (name: string, k: number) => `${name} · ${plan[k].label}`;
  if (base === 'ac') {
    const bodes = runs.map(r => (r as Extract<AnalysisResult, { kind: 'ac' }>).bode);
    const series = bodes.flatMap((b, k) => chosen(b.series, p.signal).map(s => ({ ...s, name: tag(s.name, k) })));
    // shown as a Bode plot (magnitude and phase panes)
    return { kind: 'ac', bode: { f: bodes[0].f, series }, elapsedMs: performance.now() - t0 };
  }
  const ws = runs.map(r => (r as Extract<AnalysisResult, { waves: unknown }>).waves);
  const series = ws.flatMap((w, k) => chosen(w.series, p.signal).map(s => ({ ...s, name: tag(s.name, k), values: w.t.length === ws[0].t.length ? s.values : resampleTo(w.t, s.values, ws[0].t) })));
  return { kind: 'step', waves: { t: ws[0].t, xUnit: ws[0].xUnit, series }, elapsedMs: performance.now() - t0 };
}

/** Parameter step (or temperature step, corners) of the operating point: one table, each row once per run ("V(OUT) ·
 *  85 °C"), the probes first. The runs go side by side like the other steps. */
async function stepOp(d: Doc, p: Params, probes: BscProbe[]): Promise<AnalysisResult> {
  const t0 = performance.now();
  const plan = stepRuns(d, p, stepPlan);
  const desk = D.isDesktop();
  const lanes = Math.max(1, Math.min(plan.length, desk ? nativeThreads() : poolThreads()));
  let runs: AnalysisResult[];
  try {
    analysisProgress.value = 0; analysisCount.value = null;
    runs = await inParallel(plan, lanes, async (sr: StepRun) => {
      const r = desk ? await orFitted(() => nativeAnalysis('op', {}, sr.doc, probes, undefined, false), () => engineOp(sr.doc)) : await engineOp(sr.doc);
      return withProbes(r, sr.doc, probes, {});
    }, n => { analysisProgress.value = n / plan.length; analysisCount.value = { n, of: plan.length, what: 'value' }; });
    runThreads = lanes;
  } finally { analysisProgress.value = null; analysisCount.value = null; }
  const want = (p.signal || '').trim().toLowerCase();
  const rows: { name: string; value: number; unit: string }[] = [];
  // each signal's runs one under the other: every name in the order of the first run, then each run's value of it
  const names: string[] = [];
  for (const r of runs) if (r.kind === 'op') for (const x of r.op.rows) if (!names.includes(x.name)) names.push(x.name);
  for (const nm of names) {
    if (want && nm.toLowerCase() !== want) continue;
    runs.forEach((r, k) => { const x = r.kind === 'op' ? r.op.rows.find(y => y.name === nm) : undefined; if (x) rows.push({ name: `${nm} · ${plan[k].label}`, value: x.value, unit: x.unit }); });
  }
  if (want && !rows.length) throw new Error(`There is no probe or signal "${p.signal}" in the operating point. Leave Probe to plot empty to list every signal.`);
  const note = joinNotes(...runs.map(r => r.note));
  return { kind: 'op', op: { rows }, elapsedMs: performance.now() - t0, ...(note ? { note } : {}) };
}

/** Narrow a full engine result to the probes (plus the setup's AC / DC "Output node"); the full set stays in `all`. */
async function withProbes(r: AnalysisResult, d: Doc, probes: BscProbe[], params: Params): Promise<AnalysisResult> {
  if (r.synthetic) return r;
  const map = probes.length ? await netMapOf(d) : null; // current probes need it too (AC currents from pin voltages)
  const want = (params.out || '').trim();
  const byOut = <T extends { name: string }>(all: T[]) => { const f = seriesFinder(all, d, map); return f(want) ?? f(`V(${want})`); };
  if (r.kind === 'op') {
    // the table keeps every row; the probes go on top under their schematic labels
    const rows = r.op.rows;
    const { out } = pickProbes(rows.map(x => ({ name: x.name, unit: x.unit, values: [x.value] })), 1, probes, d, map);
    const top = out.filter(s => !rows.some(x => x.name === s.name)).map(s => ({ name: s.name, value: Number(s.values[0]), unit: s.unit }));
    return { ...r, op: { rows: [...top, ...rows] } };
  }
  if (r.kind === 'ac') {
    const { out, missing } = pickBodeProbes(r.bode.series, r.bode.f, probes, d, map);
    if (want) { const s = byOut(r.bode.series); if (!s) missing.push({ label: want, kind: 'v' }); else if (!out.some(x => x.name === s.name)) out.push(s); }
    // a probe on a node with no small-signal response (supply rail, ground-tied net, at the engine floor near
    // -6000 dB) still shows it, without the phase (round-off noise down there); `all` keeps every node, rails too, so
    // a later probe or cross-probe can read a rail (a passive's current needs both pin voltages; the view hides dead nodes)
    const quiet = <T extends { magDb: ArrayLike<number>; phaseDeg: Float64Array }>(s: T): T => ({ ...s, phaseDeg: s.phaseDeg.map((ph, i) => (s.magDb[i] > -200 ? ph : NaN)) });
    const dead = out.length > 0 && !out.some(acLive);
    const note = dead ? `No small-signal path from ${(params.source || '').trim() || 'the source'} to ${out.map(s => s.name).join(', ')} at this operating point: the response is at the engine floor (about −300 dB).` : undefined;
    return { ...r, ...(note ? { note: r.note ? `${r.note} ${note}` : note } : {}), bode: { ...r.bode, series: out.map(quiet), all: r.bode.series }, missing: missing.map(x => x.label) };
  }
  if (r.kind === 'tran' || r.kind === 'dc') {
    const all = r.waves.series;
    const { out, missing } = pickProbes(all, r.waves.t.length, probes, d, map);
    if (want && r.kind === 'dc') { const s = byOut(all); if (!s) missing.push({ label: want, kind: 'v' }); else if (!out.some(x => x.name === s.name)) out.push(s); }
    return { ...r, waves: { ...r.waves, series: out, all }, missing: missing.map(x => x.label) };
  }
  return r;
}

/** Cross-probe traces ("I D_B1", "V N@…") from a full engine run (native / WASM tran: every net and part current),
 *  pushed onto `series` under the probe's label with the engine's own values; returns the probes no series resolves. */
export async function probedFromSeries(series: Series[], len: number, extra: BscProbe[], d: Doc): Promise<BscProbe[]> {
  const map = extra.length ? await netMapOf(d) : null;
  const todo = extra.filter(x => !series.some(s => s.name === x.label));
  const { out, missing } = pickProbes(series, len, todo, d, map);
  series.push(...out);
  return missing;
}

/** Cross-probe from a finished run that kept every signal (`all`): the new traces without running again. Null when the
 *  result has no full set (the caller runs the analysis again with the trace). */
export async function addTracesFromAll(r: AnalysisResult, extra: BscProbe[]): Promise<{ result: AnalysisResult; missing: string[] } | null> {
  const d = analysisDoc().doc;
  const map = extra.length ? await netMapOf(d) : null;
  if ((r.kind === 'tran' || r.kind === 'dc') && r.waves.all) {
    const { out, missing } = pickFromAll(r.waves, extra.filter(x => !r.waves.series.some(s => s.name === x.label)), d, map);
    return { result: { ...r, waves: { ...r.waves, series: [...r.waves.series, ...out] } }, missing: missing.map(x => x.label) };
  }
  if (r.kind === 'ac' && r.bode.all) {
    // the full AC set (r.bode.all, rails included): look the trace up in it
    const { out, missing } = pickBodeProbes(r.bode.all, r.bode.f, extra.filter(x => !r.bode.series.some(s => s.name === x.label)), d, map);
    return { result: { ...r, bode: { ...r.bode, series: [...r.bode.series, ...out] } }, missing: missing.map(x => x.label) };
  }
  return null;
}

/** Probes read out of a run's `all` series; from a peak-detect copy (`allT`) they are put on the run's time axis `t`. */
function pickFromAll(w: { t: ArrayLike<number>; all?: Series[]; allT?: ArrayLike<number> }, probes: BscProbe[], d: Doc, map: NetMap | null): { out: Series[]; missing: BscProbe[] } {
  if (!w.allT) return pickProbes(w.all!, w.t.length, probes, d, map);
  const { out, missing } = pickProbes(w.all!, w.allT.length, probes, d, map);
  return { out: out.map(s => ({ ...s, values: resampleTo(w.allT!, s.values, w.t) })), missing };
}

/** The plotted traces again after the circuit's probes changed (a probe placed or deleted with the result on screen),
 *  read from a result that kept every signal; null when it did not (the caller runs the analysis again). */
export async function reprobe(r: AnalysisResult, extra: BscProbe[]): Promise<AnalysisResult | null> {
  const d = analysisDoc().doc;
  const probes = plotted(d, extra);
  const map = probes.length ? await netMapOf(d) : null;
  if ((r.kind === 'tran' || r.kind === 'dc') && r.waves.all) {
    // a peak-detect copy: the probes the run kept at every step stay as they are, only the others come from the copy
    const kept = r.waves.allT ? r.waves.series.filter(s => probes.some(p => p.label === s.name)) : [];
    const { out, missing } = pickFromAll(r.waves, probes.filter(p => !kept.some(s => s.name === p.label)), d, map);
    return { ...r, waves: { ...r.waves, series: probes.map(p => kept.find(s => s.name === p.label) ?? out.find(s => s.name === p.label)).filter((s): s is Series => !!s) }, missing: missing.map(x => x.label) };
  }
  if (r.kind === 'ac' && r.bode.all) {
    const { out, missing } = pickBodeProbes(r.bode.all, r.bode.f, probes, d, map);
    return { ...r, bode: { ...r.bode, series: out }, missing: missing.map(x => x.label) };
  }
  return null;
}

/** A native simulate call of the window's Simulate run carries the run's id: its progress and Cancel are its own (HX2-5). */
function withRunId<T extends Record<string, unknown>>(args: T): T {
  const id = D.uiRunId();
  return id ? { ...args, runId: id } : args;
}

/** bs-engine's net map of the circuit (WASM netMap), null when the pkg is missing or fails. */
// one net map per document object: a run asks for it several times (probes, desktop save list, cross-probes), and the
// documents are never mutated in place (an edit makes a new one)
const netMaps = new WeakMap<object, NetMap | null>();
async function netMapOf(d: Doc): Promise<NetMap | null> {
  if (!wasmAvailable()) return null;
  if (netMaps.has(d)) return netMaps.get(d)!;
  let map: NetMap | null = null;
  try { const m = await loadWasmModule(); map = typeof m.netMap === 'function' ? m.netMap(JSON.stringify(d)) : null; }
  catch (e) { map = null; showToast(`The engine could not map the circuit's nets (${(e as Error)?.message || e}). Probes on nets show as not in this run.`, 6000); }
  netMaps.set(d, map);
  return map;
}

/** The net map of the circuit analyses run on (the readouts of a transient run at the Analysis plot's playhead use it). */
export const analysisNetMap = (): Promise<NetMap | null> => netMapOf(analysisDoc().doc);

/** AC / DC sweep on the Rust engine compiled to WASM (bs-wasm `ac`, `dcSweep`): every node and current it returns
 *  (withProbes narrows the plot to the probes), except a DC sweep too big to hold them all: then only the probes'
 *  signals. Null when the package is absent. */
async function wasmSweep(kind: 'ac' | 'dc', p: Params, d: Doc, probes: BscProbe[] = [], onProgress?: (share: number) => void): Promise<AnalysisResult | null> {
  if (!wasmAvailable()) return null;
  const t0 = performance.now();
  const n = (s: string | undefined, def: number) => { const v = parseEng(s ?? ''); return isFinite(v) ? v : def; };
  const sources = d.parts.filter(x => /^(vdc|vsin|vpulse|vpwl|idc|isin|battery)$/.test(x.type));
  const want = (p.source ?? '').trim();
  // a source named in the setup must exist (it used to fall back to another source silently)
  const named = want ? d.parts.find(x => x.id === want) ?? d.parts.find(x => x.id.toLowerCase() === want.toLowerCase()) : undefined;
  if (want && !named) throw new Error(`There is no part ${want} in this circuit to ${kind === 'ac' ? 'drive the AC sweep' : 'sweep'}. Sources: ${sources.map(x => x.id).join(', ') || 'none'}. Fix the source in the setup (F6).`);
  // the engine sweeps independent sources only (a battery model has no settable DC value)
  const sweepable = sources.filter(x => x.type !== 'battery');
  if (kind === 'dc' && named?.type === 'battery') throw new Error(`${named.id} is a battery, which the DC sweep cannot step. Sweep a DC voltage or current source (vdc, idc) instead${sweepable.length ? ` (${sweepable.map(x => x.id).join(', ')})` : ''}.`);
  const src = named?.id ?? (kind === 'dc' ? sweepable.find(x => x.type === 'vdc' || x.type === 'idc') ?? sweepable[0] : sources[0])?.id;
  if (!src) throw new Error(`The circuit has no source to ${kind === 'ac' ? 'drive the AC sweep' : 'sweep'}${kind === 'dc' && sources.length ? ' (a battery cannot be stepped, use a vdc / idc source)' : ''}. Add one or name it in the setup.`);
  const json = JSON.stringify(d);
  // points x signals past the budget: the engine keeps only the probed series (and the Output node)
  let names: string[] | undefined;
  if (kind === 'dc') {
    const map = await netMapOf(d);
    const pts = Math.floor(Math.abs((n(p.stop, 12) - n(p.start, 0)) / n(p.step, 0.01))) + 1;
    if (map && pts * (map.netNames.length + d.parts.length) > ALL_BUDGET) {
      names = requestNames(probes, d, map);
      const out = (p.out || '').trim();
      if (out) names.push(out, `V(${out})`);
    }
  }
  let r: any;
  try {
    // in a pool worker: a sweep can take minutes (slow convergence at every point) and must stay cancellable
    r = kind === 'ac' ? await runCall('ac', [json, src, n(p.fStart, 1), n(p.fStop, 1e6), Math.max(1, Math.round(n(p.ppd, 50)))])
      : await runCall('dcSweep', [json, src, n(p.start, 0), n(p.stop, 12), n(p.step, 0.01), names], onProgress ? { at: 6, fn: onProgress } : undefined);
  } catch (e) {
    if (/cancelled/i.test((e as Error)?.message ?? '')) throw e;
    const ds = toDiags(e);
    C.docDiags.value = [...C.docDiags.peek().filter(x => x.source !== 'wasm-analysis'), ...ds.map(x => ({ ...x, source: 'wasm-analysis' }))];
    throw new Error(leadDiag(ds)?.message ?? 'The engine could not run the sweep.');
  }
  if (typeof r === 'string') r = JSON.parse(r);
  // a successful run clears the previous run's errors
  if (C.docDiags.peek().some(x => x.source === 'wasm-analysis')) C.docDiags.value = C.docDiags.peek().filter(x => x.source !== 'wasm-analysis');
  const ms = performance.now() - t0;
  const warn = warningNote(r.diags);
  if (kind === 'ac') return { kind, elapsedMs: ms, ...(warn ? { note: warn } : {}), bode: { f: Float64Array.from(r.f ?? []), series: (r.series ?? []).map((s: any) => ({ name: s.name, magDb: Float64Array.from(s.mag_db ?? s.magDb ?? []), phaseDeg: unwrapDeg(Float64Array.from(s.phase_deg ?? s.phaseDeg ?? [])) })) } };
  const unit = d.parts.find(x => x.id === src)?.type.startsWith('i') ? 'A' : 'V';
  const note = joinNotes(names ? `All signals skipped: this sweep would hold every net and current at ${Math.round(Math.abs((n(p.stop, 12) - n(p.start, 0)) / n(p.step, 0.01)) + 1).toLocaleString('en-US')} points. Only the probes were kept.` : undefined, warn);
  return { kind, elapsedMs: ms, ...(note ? { note } : {}), waves: { t: Float64Array.from(r.t ?? []), xUnit: unit, series: (r.series ?? []).map((s: any) => ({ name: s.name, unit: s.unit, values: Float64Array.from(s.values ?? []) })) } };
}

/** Native engine (bs-engine on a worker thread in the desktop app, AG2's `simulate` command; ngspice for circuits with
 *  vendor models). Every signal of the run except ngspice's subcircuit internals; withProbes picks the probes. */
/** `keepAll`: ngspice keeps every vector however long the run (the user did not choose Keep less). */
/** `live`: the Analysis view plots the run so far while it goes (a Simulate transient; not the runs of a parameter step or FFT). */
async function nativeAnalysis(kind: 'tran' | 'op' | 'ac' | 'dc', p: Params, d: Doc, probes: BscProbe[] = [], run?: NativeRun, keepAll = true, live = false, keepLess = false): Promise<AnalysisResult> {
  const t0 = performance.now();
  // as the fields read them: "1M" is mega here and in the built-in sweeps, but milli to the desktop engines, which read SPICE
  // text ("1M" as a stop frequency was refused there as 1 mHz). Text that is no number goes on, for their message.
  const n = (s: string | undefined) => { const v = parseEng(s ?? ''); return isFinite(v) ? v : s; };
  const args: Record<string, unknown> =
    kind === 'tran' ? { stop: n(p.stop), maxStep: n(p.maxStep), method: p.method, uic: p.uic, ...(p.maxStepAuto === 'yes' ? { autoStep: true } : {}) } :
    kind === 'ac' ? { source: p.source, fStart: n(p.fStart), fStop: n(p.fStop), ptsPerDec: Math.max(1, Math.round(parseEng(p.ppd ?? '') || 20)) } :
    kind === 'dc' ? { source: p.source, start: n(p.start), stop: n(p.stop), step: n(p.step) } : { gmin: p.gmin, srcStep: p.srcStep };
  // ngspice keeps only these when a long run would return too much (bs_models::accurate::save_for_run)
  if (kind !== 'op' && probes.length && needsAccurate(d)) args.probes = probeVectors(probes, d, await netMapOf(d));
  if (kind !== 'op' && keepAll) args.keepAll = true;
  // Keep less, chosen by the user (before a big run, or after one stopped at its memory limit): an ngspice run keeps the
  // probed signals only, each at every step (bs_models::accurate keepLess)
  if (kind === 'tran' && keepLess && !keepAll && needsAccurate(d)) args.keepLess = true;
  if (run) args.runGroup = run.group;
  // the Newton predictor (Simulate menu, off by default): the Simulate transient on the built-in engine only
  if (kind === 'tran' && live && predictorOn.peek() && !needsAccurate(d)) args.predictor = true;
  let r: any;
  // the plot of the run so far (desktop simulate_live), armed before the run starts
  const watching = live && kind === 'tran' && probes.length ? await watchRun(d, probes, p, args, t0) : null;
  // typed: the long arrays are Float64Array views of the reply, not copies (a long run is gigabytes)
  try { r = await D.simulate(JSON.stringify(d), kind, withRunId(args), undefined, { typed: true }); watching?.(); runPhase.value = { label: 'drawing the result' }; }
  catch (e) {
    watching?.();
    const ds = Array.isArray(e) ? (e as Diag[]) : D.normalizeDiags(e);
    // Cancel is not a finding about the circuit (the caller says it was cancelled), and after another value of a
    // parameter step failed, Diagnostics keeps that failure
    if (run?.over || ds.some(x => /^Simulation cancelled/.test(x.message))) throw Object.assign(new Error(ds[0]?.message ?? 'Simulation cancelled.'), { diags: ds });
    const psp = ds.find(x => x.code === 'E_PSPICE_MISSING');
    if (psp) {
      // not an error of the circuit: a warning in Diagnostics (with the steps as its fix), and the built-in run follows
      C.docDiags.value = [...C.docDiags.peek().filter(x => x.source !== 'native'), { ...psp, severity: 'warning' as const, source: 'native' as const }];
      throw new PspiceMissing(psp.message);
    }
    C.docDiags.value = [...C.docDiags.peek().filter(x => x.source !== 'native'), ...ds.map(x => ({ ...x, source: 'native' as const }))];
    // the Diags go with the error: the Analysis view words the failure from their part / time fields
    throw Object.assign(new Error(leadDiag(ds)?.message ?? 'The native engine failed.'), { diags: ds });
  }
  // a successful run clears the previous run's errors and shows its warnings (ngspice's "timestep too small", a long
  // run that kept only the probed signals)
  // (ngspice runs only: a bs-engine run repeats the live engine's own validation warnings, already in Diagnostics)
  // accurate-mode runs: ngspice, or PSpice for circuits with Cadence-encrypted vendor models (same result shape)
  const accurate = r.engine === 'ngspice' || r.engine === 'pspice';
  const warns = accurate ? D.normalizeDiags(r.diags ?? []).filter(x => x.severity === 'warning') : [];
  if (!run?.over && (warns.length || C.docDiags.peek().some(x => x.source === 'native'))) C.docDiags.value = [...C.docDiags.peek().filter(x => x.source !== 'native'), ...warns];
  const limited = warns.some(x => x.code === 'W_SAVE_PROBES');
  const ms = performance.now() - t0;
  const ngspice = accurate;
  const pspice = r.engine === 'pspice';
  // a bs-engine run's own warnings (W_DC_CYCLE, W_GMIN_SHUNT, a fuse that blew) go with its result
  // an ngspice run that needed the automatic convergence-aid re-run says so under the plot too (W_CONVERGENCE_AIDS)
  // (and one whose Auto step failed and ran again at 0.3.8's step, W_AUTO_STEP_FALLBACK)
  const note = accurate ? warns.filter(x => x.code === 'W_AUTO_STEP_FALLBACK' || x.code === 'W_CONVERGENCE_AIDS').map(x => x.message).join(' ') || undefined : warningNote(r.diags);
  // accurate-mode (ngspice) runs can return every node and source inside the vendor subcircuits too
  // (V(XU9_A.21), V(A.XU9_A.XCLAWN.AG1#BRANCH_1_0), I(B.XU9_A.XCL_AMP.BGVO+), hundreds per op-amp): never kept
  // (only ngspice names them so: bs-engine nets keep their label text, which may contain a dot)
  const keep = (s: any) => !ngspice || !internalVector(String(s.name));
  if (kind === 'ac') {
    return { kind, elapsedMs: ms, ngspice, ...(pspice ? { pspice } : {}), ...(note ? { note } : {}), limited, bode: { f: Float64Array.from(r.f ?? []), series: (r.series ?? []).filter(keep).map((s: any) => ({ name: s.name, magDb: Float64Array.from(s.mag_db ?? []), phaseDeg: unwrapDeg(Float64Array.from(s.phase_deg ?? [])) })) } };
  }
  if (kind === 'op') {
    const rows: { name: string; value: number; unit: string }[] = [];
    (r.net_names ?? []).forEach((nm: string, i: number) => { if (nm && i > 0 && keep({ name: `V(${nm})` })) rows.push({ name: `V(${nm})`, value: r.node_v[i], unit: 'V' }); });
    (r.part_ids ?? []).forEach((id: string, i: number) => {
      const pi = r.pin_i?.[i]; if (pi?.length) rows.push({ name: `I(${id})`, value: pi[0], unit: 'A' });
      if (typeof r.power?.[i] === 'number') rows.push({ name: `P(${id})`, value: r.power[i], unit: 'W' });
    });
    // ngspice reports branch currents by vector name (I(V1), I(RLOAD)), not per part
    for (const [nm, v] of Object.entries(r.currents ?? {})) if (keep({ name: nm }) && typeof v === 'number') rows.push({ name: nm, value: v, unit: 'A' });
    return { kind, elapsedMs: ms, ngspice, ...(pspice ? { pspice } : {}), ...(note ? { note } : {}), op: { rows } };
  }
  return { kind, elapsedMs: ms, ngspice, ...(pspice ? { pspice } : {}), ...(note ? { note } : {}), ...(args.predictor && !accurate ? { predictor: true } : {}), limited, waves: { t: f64(r.t), xUnit: kind === 'tran' ? 's' : (d.parts.find(q => q.id === p.source)?.type?.startsWith('i') ? 'A' : 'V'),
    series: (r.series ?? []).filter(keep).map((s: any) => ({ name: s.name, unit: s.unit, values: f64(s.values) })) } } as AnalysisResult;
}

/** The plot of a Simulate transient while it runs (panels/analysis/live.ts): arms the desktop's view of the run so far
 *  for the signals of the probes, then looks every LIVE_EVERY ms and puts the run so far, through the same probe picking
 *  as the result, in liveResult. The data so far is thinned in Rust to LIVE_SLICES slices of the run (lowest and highest
 *  value of each), never a copy of the run. Returns the function that stops the looks (liveResult stays until the
 *  caller puts the full result in its place). */
let liveStopping: Promise<unknown> = Promise.resolve();
async function watchRun(d: Doc, probes: BscProbe[], p: Params, args: Record<string, unknown>, t0: number): Promise<() => void> {
  const stop = parseEng(p.stop ?? ''), start = parseEng(p.start ?? '');
  if (!D.isDesktop() || !(stop > 0) || !liveView.peek()) return () => {};
  const map = await netMapOf(d);
  const names = needsAccurate(d) ? ((args.probes as string[] | undefined) ?? probeVectors(probes, d, map)) : requestNames(probes, d, map);
  if (!names.length) return () => {};
  liveResult.value = null;
  // the previous run's stop must not land after this arm (a start-up kick runs again at once)
  await liveStopping;
  // (this run's own view, also when the run ends after the window has started another, HX2-9)
  const rid = D.uiRunId();
  await D.simulateLive(names, stop / LIVE_SLICES, rid);
  let over = false, timer: ReturnType<typeof setTimeout> | null = null;
  const look = async () => {
    timer = null;
    const pic = over ? null : await D.simulateLive(undefined, undefined, rid);
    if (over) return;
    if (pic && pic.t.length > 1) {
      try {
        const n = pic.t.length, upTo = Number(pic.t[n - 1]);
        // a NaN point at the stop time: the plot keeps the whole run's time axis and the traces grow along it
        const t = new Float64Array(n + 1); t.set(pic.t); t[n] = Math.max(stop, upTo);
        const series = pic.series.map(s => { const v = new Float64Array(n + 1); v.set(s.values); v[n] = NaN; return { name: s.name, unit: s.unit, values: v }; });
        let r = await withProbes({ kind: 'tran', elapsedMs: performance.now() - t0, ngspice: pic.engine === 'ngspice', waves: { t, xUnit: 's', series } }, d, probes, p);
        if (r.kind === 'tran' && start > 0) r = { ...r, waves: sliceFrom(r.waves, start) };
        if (!over) liveResult.value = { ...withProbeColours(r), live: { upTo, stop, engine: pic.engine } } as LiveResult;
      } catch { /* a look that cannot be drawn: the next one, or the result */ }
    }
    if (!over) timer = setTimeout(look, LIVE_EVERY);
  };
  timer = setTimeout(look, LIVE_EVERY);
  return () => { over = true; if (timer) clearTimeout(timer); liveStopping = D.simulateLiveStop(rid); };
}

/** A Float64Array as it is (a view of the native reply), anything else copied into one. */
function f64(x: ArrayLike<number> | null | undefined): Float64Array {
  return x instanceof Float64Array ? x : Float64Array.from(x ?? []);
}

// Another circuit (open, example, tab switch): results and errors of analyses on the previous one no longer apply.
let lastRoot: unknown = null;
C.onChange(e => {
  if (e.kind !== 'load' || e.root === lastRoot) return;
  lastRoot = e.root;
  const stale = (x: Diag) => x.source === 'native' || x.source === 'wasm-analysis' || x.code === 'E_EXPORT' || x.code === 'E_MODEL';
  if (C.docDiags.peek().some(stale)) C.docDiags.value = C.docDiags.peek().filter(x => !stale(x));
});
