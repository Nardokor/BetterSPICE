// Tolerance analysis run: the circuit's toleranced parts, the plan of runs from the engine, the runs in the worker pool
// (never more than MAX_JOBS at once, each result reduced to its measurements and a curve on a shared grid as soon as it
// arrives), then the statistics. The sweeps (AC, DC, operating point) are injected by the adapter that owns them.
import type { BscDoc, BscProbe, Diag } from '@/engine/types';
import { needWasm, toDiags } from '@/engine/wasm';
import { evalAll, type MData, type MeasureDef, type MeasureResult } from '@/panels/measure/measure';
import type { AnalysisResult } from './types';
import { runTrans, setCallLanes } from './pool';
import { TranError, type TranOut } from './tranCore';
import {
  applicable, autoMeasures, gridOf, resampleF32, summarize, MAX_JOBS, MAX_RUNS, WC_FULL_MAX,
  type TolBase, type TolCurve, type TolMode, type TolPart, type TolResult, type TolRun,
} from './tolerance';

export class TolError extends Error {
  /** the engine's Diags behind the message, so the panel shows message and fix as two texts */
  readonly diags: Diag[];
  constructor(message: string, diags: Diag[] = []) { super(message); this.diags = diags; }
}

export interface TolSetup {
  base: TolBase; mode: TolMode;
  /** Monte Carlo runs */
  n: number; seed: number;
  /** the measurement that orders the corners of a worst case with many parts (by name; empty: the first) */
  metric: string;
}

export interface TolCtx {
  doc: BscDoc;
  setup: TolSetup;
  extra: BscProbe[];
  tran: { stop: number; maxStep: number; start: number };
  /** the circuit's saved measurements */
  saved: MeasureDef[];
  /** AC / DC / operating point of each document (probes only), `limit` at a time; a run the engine refuses comes back as
   *  `{ error }`, a cancel rejects */
  sweepMany: (docs: BscDoc[], limit: number, each: (k: number) => void) => Promise<(AnalysisResult | { error: string })[]>;
  progress: (p: number) => void;
  /** runs finished and runs in all (the nominal one counts), for the progress line */
  count?: (n: number, of: number) => void;
}

/** A copy of the document with the part values of one run. */
export function withValues(d: BscDoc, parts: TolPart[], values: number[]): BscDoc {
  const out: BscDoc = { ...d, parts: d.parts.map(q => ({ ...q })) };
  parts.forEach((tp, i) => {
    const k = out.parts.findIndex(q => q.id === tp.id);
    if (k >= 0) out.parts[k] = { ...out.parts[k], p: { ...(out.parts[k].p ?? {}), [tp.key]: values[i] } };
  });
  return out;
}

const CLOUD_POINTS = 500;
/** Runs handed to the pool at a time (their documents are copies of the circuit). */
const BATCH = 36;

/** A run reduced as it arrives: its curves on the shared grid and, once the measurements are known, their values (the
 *  nominal run keeps its data so the measurements can be chosen from its signal names). */
type Raw = { data?: MData; measures?: MeasureResult[]; curves: { name: string; unit: string; y: Float32Array }[] } | { error: string };

export async function runTolerance(ctx: TolCtx): Promise<TolResult> {
  const { setup, doc } = ctx;
  if (setup.mode === 'mc' && !(setup.n >= 1 && setup.n <= MAX_RUNS)) throw new TolError(`The number of runs must be between 1 and ${MAX_RUNS.toLocaleString('en-US')}.`);
  let m: any;
  try { m = await needWasm('The tolerance analysis'); } catch (e) { throw new TolError((e as Error).message); }
  if (typeof m.tolParts !== 'function' || typeof m.tolPlan !== 'function') throw new TolError('The engine package is older than this app. Rebuild it with scripts/build-wasm.ps1.');
  // a part with no live model would be left out of every run
  try { m.tolCheck?.(JSON.stringify(doc)); } catch (e) { const ds = toDiags(e), d = ds[0]; throw new TolError(d ? `${d.message} ${d.fix ?? ''}`.trim() : (e as Error).message, ds); }
  let parts: TolPart[];
  try { parts = m.tolParts(JSON.stringify(doc)); } catch (e) { throw new TolError(toDiags(e)[0]?.message ?? 'The engine could not read the circuit.'); }
  if (!parts.length) throw new TolError('No part has a tolerance. Select a part and set Tolerance in the Inspector.');
  const partsJson = JSON.stringify(parts);
  const plan = (kind: string, n = 0, seed = 0, effect?: number[]): number[][] => m.tolPlan(partsJson, kind, n, seed, effect);

  let grid: Float64Array | null = null, xUnit = 's', xLog = false;
  // every run is counted from the start, the nominal one too: the total is known before the first run ends (a total that
  // grew from 1 to the real count read 100 % after the nominal run, then fell back)
  const done = { n: 0, total: 1 };
  const report = () => { ctx.progress(Math.min(1, done.n / done.total)); ctx.count?.(done.n, done.total); };
  const bump = () => { done.n++; report(); };

  // one batch of runs: documents out, reduced results back in order
  let defs: MeasureDef[] = [], saved = false;
  const reduce = (data: MData, x: ArrayLike<number> | null, series: { name: string; unit: string; values: ArrayLike<number> }[], first: boolean): Raw => {
    if (first && x) {
      grid = setup.base === 'ac' ? Float64Array.from(x) : gridOf(x, CLOUD_POINTS);
    }
    const curves = x && grid ? series.map(s => ({ name: s.name, unit: s.unit, y: setup.base === 'ac' ? Float32Array.from(s.values as ArrayLike<number>) : resampleF32(x, s.values, grid!) })) : [];
    const measures = defs.length ? evalAll(defs, data) : undefined;
    return measures ? { measures, curves } : { data, curves };
  };
  const runBatch = async (docs: BscDoc[], first = false): Promise<Raw[]> => {
    if (setup.base === 'tran') {
      const jobs = docs.map(d => ({ doc: d, stop: ctx.tran.stop, maxStep: ctx.tran.maxStep, start: ctx.tran.start, extra: ctx.extra, only: false }));
      const out = await runTrans(jobs, () => {}, {
        cap: MAX_JOBS,
        reduce: (o: TranOut, k: number) => { const r = reduce({ kind: 'time', x: o.t, series: o.series }, o.t, o.series, first && k === 0); bump(); return r as unknown as TranOut; },
        onError: (e: Error) => { bump(); return { error: e.message } as unknown as TranOut; },
      });
      return out as unknown as Raw[];
    }
    const res = await ctx.sweepMany(docs, setup.base === 'op' ? 1 : MAX_JOBS, () => bump());
    return res.map((r, k) => {
      if ('error' in r) return r;
      if (r.kind === 'ac') {
        xUnit = 'Hz'; xLog = true;
        return reduce({ kind: 'ac', f: r.bode.f, series: r.bode.series }, r.bode.f, r.bode.series.map(s => ({ name: s.name, unit: 'dB', values: s.magDb })), first && k === 0);
      }
      if (r.kind === 'op') { const data: MData = { kind: 'op', rows: r.op.rows }; return defs.length ? { measures: evalAll(defs, data), curves: [] } : { data, curves: [] }; }
      if (r.kind === 'dc') {
        xUnit = r.waves.xUnit ?? 'V';
        return reduce({ kind: 'time', x: r.waves.t, series: r.waves.series }, r.waves.t, r.waves.series, first && k === 0);
      }
      return { error: `Unexpected ${r.kind} result.` };
    });
  };

  // the nominal run first: it fixes the cloud grid, the signal names and the measurements, and a circuit that does not run stops here
  setCallLanes(setup.base === 'op' ? 1 : MAX_JOBS);
  const nominalVals = parts.map(p => p.nominal);
  // the runs to come, from the plans (the nested corner plan only depends on the order of its runs, not their number)
  const nominalPlan = setup.mode === 'mc' ? null : parts.length <= WC_FULL_MAX ? plan('corners') : null;
  const oatPlan = setup.mode !== 'mc' && parts.length > WC_FULL_MAX ? plan('oat') : null;
  const nestedLen = oatPlan ? plan('nested', 0, 0, parts.map(() => 0)).length : 0;
  done.total = 1 + (setup.mode === 'mc' ? setup.n : nominalPlan ? nominalPlan.length : (oatPlan?.length ?? 0) + nestedLen);
  report();
  let nominalRaw: Raw;
  try { [nominalRaw] = await runBatch([withValues(doc, parts, nominalVals)], true); }
  catch (e) { throw e instanceof TranError ? new TolError(e.message) : e; }
  finally { setCallLanes(1); }
  if ('error' in nominalRaw) throw new TolError(`The nominal run failed, so there is nothing to compare: ${nominalRaw.error}`);
  const nd = nominalRaw.data;
  if (!nd) throw new TolError('The nominal run returned no data.');
  const names = nd.kind === 'op' ? nd.rows.map(r => r.name) : nd.series.map(s => s.name);
  if (nd.kind !== 'op' && !names.length) throw new TolError('No probe to measure. Press P and click a net.');
  const savedFit = applicable(ctx.saved, setup.base);
  const fMid = nd.kind === 'ac' && nd.f.length ? Math.sqrt(nd.f[0] * nd.f[nd.f.length - 1]) : undefined;
  if (savedFit.length) { defs = savedFit; saved = true; } else defs = autoMeasures(setup.base, names, fMid);
  const measure = (r: Raw): MeasureResult[] => 'error' in r ? defs.map(d => ({ name: d.name, kind: d.kind, value: null, unit: '', pass: d.min !== undefined || d.max !== undefined ? false : null, note: r.error })) : r.measures ?? evalAll(defs, r.data!);
  const nominal = measure(nominalRaw);

  const curves: TolCurve[] = (nominalRaw.curves ?? []).map(c => ({ name: c.name, unit: c.unit, nominal: c.y, runs: [] }));
  const runs: TolRun[] = [];
  const take = (vals: number[], r: Raw) => {
    runs.push({ values: vals, measures: measure(r), ...('error' in r ? { error: r.error } : {}) });
    for (const c of curves) {
      const got = 'error' in r ? undefined : r.curves.find(x => x.name === c.name);
      c.runs.push(got ? got.y : new Float32Array(0));
    }
  };
  const doRuns = async (plan: number[][]) => {
    for (let a = 0; a < plan.length; a += BATCH) {
      const chunk = plan.slice(a, a + BATCH);
      setCallLanes(setup.base === 'op' ? 1 : MAX_JOBS);
      let out: Raw[];
      try { out = await runBatch(chunk.map(v => withValues(doc, parts, v))); }
      catch (e) { throw e instanceof TranError ? new TolError(e.message) : e; }
      finally { setCallLanes(1); }
      chunk.forEach((v, k) => take(v, out[k]));
    }
  };

  let corners: TolResult['corners'] = null;
  if (setup.mode === 'mc') {
    await doRuns(plan('mc', setup.n, setup.seed));
  } else if (parts.length <= WC_FULL_MAX) {
    corners = 'all';
    await doRuns(nominalPlan ?? plan('corners'));
  } else {
    corners = 'ordered';
    await doRuns(oatPlan ?? plan('oat'));
    const mi = Math.max(0, defs.findIndex(d => d.name === setup.metric));
    const effect = parts.map((_, i) => { const h = runs[2 * i + 1].measures[mi]?.value, l = runs[2 * i].measures[mi]?.value; return h != null && l != null ? h - l : 0; });
    const nested = plan('nested', 0, 0, effect);
    // the plan's real length (the count above came from the same plan)
    if (done.n + nested.length !== done.total) { done.total = done.n + nested.length; report(); }
    await doRuns(nested);
  }
  const sum = summarize(parts, setup.mode, defs, nominal, runs, corners === 'ordered');
  return {
    base: setup.base, mode: setup.mode, n: runs.length, seed: setup.seed, parts, defs, saved,
    x: grid, xUnit, xLog, curves, nominal, runs, corners, ...sum,
  };
}
