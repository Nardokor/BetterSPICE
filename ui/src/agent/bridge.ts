// In-webview side of the AI control API (docs/AGENT_API.md). Owned by AG2.
//
// Agents speak JSON-RPC to the desktop app on ws://127.0.0.1:47800 (or to `bspice serve` in dev). Each
// request reaches this bridge, which runs it through the SAME editor API the user's clicks use
// (ui/src/state/circuit.ts applyOps / select / viewFocus ..., ui/src/state/sim.ts), and replies.
// Editor events (circuit.changed, selection.changed, view.changed, sim.*) are pushed back to agents.
//
// Transports:
//  - desktop (Tauri): event `agent://request` in, commands `agent_reply` / `agent_emit` out;
//  - browser (dev):   WebSocket to ws://127.0.0.1:47800/ui served by `bspice serve`.
// Importing this module starts the bridge once (main.tsx: `import './agent/bridge';`).
import { quantityOf } from '@/engine/probepair';
import { bypassOf } from '@/editor/bypass';
import { effect, signal } from '@preact/signals';
import * as C from '../state/circuit';
import * as S from '../state/sim';
import * as U from '../state/ui';
import * as D from './desktop';
import { flatten, hasSheets, withAuxLabels } from '../editor/flatten';
import { sampleEnergy } from '../state/energy';
import './desktop-shell'; // recent files, Explorer opens, close prompt, About versions (desktop)
import type { Pt, BscProbe } from '../engine/types';
import { probeName } from '../engine/probeName';
import { evalAll, allPassOf, type MData, type MeasureDef } from '../panels/measure/measure';
import { autoStepOf } from '../panels/analysis/autoStepDoc';
import { LIMITS } from '../web/claude/shape';
import { loopSummary, loopToJson } from '../panels/analysis/loopGain';
import { measure, simSummary, namesUnlabelled, type SummaryOpts } from './simSummary';

type Json = any;
export interface AgentRequest { rid: number; method: string; params: Json; author: string }

class RpcError extends Error {
  constructor(public code: number, message: string, public data?: Json) { super(message); }
}
const E_METHOD = -32601, E_PARAMS = -32602, E_TOOL = -32010;
/** The run tools on an empty schematic: nothing to run (as the window's Run and Simulate, which are off then). */
export const EMPTY_TOOL = 'The schematic is empty. Add a part with add_part or place_part first.';
function needParts() { if (S.circuitEmpty.peek()) throw new RpcError(E_TOOL, EMPTY_TOOL); }

/** Pinned notes placed by agents (`annotate`). The canvas can draw these (AG4); the bridge also toasts them. */
export const annotations = signal<{ id: number; at: Pt; text: string; author: string; time: number }[]>([]);
/** Result of the last `simulate` run requested through the bridge (the analysis view may show it). */
export const lastSimulation = signal<{ analysis: string; result: Json; author: string; time: number } | null>(null);
/** Bridge status for the UI: transport and whether an agent spoke recently. */
export const bridgeState = signal<{ transport: 'tauri' | 'relay' | 'none'; connected: boolean; lastAgent: string | null }>({ transport: 'none', connected: false, lastAgent: null });

const fn = (mod: any, name: string): ((...a: any[]) => any) | null => (typeof mod?.[name] === 'function' ? mod[name] : null);

function need<T>(v: T | undefined | null, what: string): T {
  if (v === undefined || v === null) throw new RpcError(E_PARAMS, `Missing parameter ${what}.`);
  return v;
}
function isPt(v: any): v is Pt { return Array.isArray(v) && v.length === 2 && v.every(n => Number.isInteger(n)); }
function needPt(v: any, what: string): Pt {
  if (!isPt(v)) throw new RpcError(E_PARAMS, `Parameter ${what} must be an [x, y] integer grid point, got ${JSON.stringify(v)}.`);
  return v;
}
function agentName(author: string) { return author.startsWith('ai:') ? author.slice(3) : author; }
function withoutAuthor(p: Json) { const { author, ...rest } = p || {}; return rest; }

/* ------------------------------------------------------------ presence */
let presenceTimer: ReturnType<typeof setTimeout> | null = null;
function presence(author: string, action: string, at?: Pt | null) {
  if (!author.startsWith('ai:')) return;
  const name = agentName(author);
  bridgeState.value = { ...bridgeState.peek(), lastAgent: name };
  try { U.agentPresence.value = { name, action }; } catch { /* ui.ts not loaded */ }
  if (at) fn(C, 'moveAiCursor')?.(name, at, action);
  if (presenceTimer) clearTimeout(presenceTimer);
  presenceTimer = setTimeout(() => {
    try { if (U.agentPresence.peek()?.name === name) U.agentPresence.value = null; } catch { /* */ }
    fn(C, 'hideAiCursor')?.();
  }, 4000);
}
/** `ids` of a request: a list, or one id ("ids.map is not a function" came back for a plain string). */
function idList(v: unknown): string[] {
  if (typeof v === 'string' && v) return [v];
  if (Array.isArray(v) && v.length && v.every(x => typeof x === 'string')) return v as string[];
  throw new RpcError(E_PARAMS, 'Parameter ids must be a list of element ids, for example ["R1"].');
}
const following = () => { try { return U.followAI.peek() !== false; } catch { return true; } };

function pointsOf(ids: string[]): Pt[] {
  const d = C.doc.peek(), pts: Pt[] = [];
  const set = new Set(ids);
  for (const p of d.parts) if (set.has(p.id)) pts.push(...(p.pins as Pt[]));
  return pts;
}

/* ------------------------------------------------------------ edits */
function applyAs(ops: Json[], author: string) {
  if (!Array.isArray(ops) || !ops.length) throw new RpcError(E_PARAMS, 'apply needs ops, a non-empty array of op objects. See docs/AGENT_API.md.');
  const before = new Set(C.doc.peek().parts.map(p => p.id));
  // A rejected batch pushes a new Diag object at the END of docDiags. Do not compare list lengths: the list is
  // capped at 20 and drops an identical earlier message, so a repeated bad batch left the length unchanged and
  // was reported as "No change".
  const lastBefore = C.docDiags.peek().slice(-1)[0];
  // An agent's wire joins its two ends and nothing else, as a drawn one does: the plain L could run through other pins
  // and short them without a word (2026-11-08, a test RC filter's capacitor). `avoid: false` asks for the plain L.
  const clean = ops.map(o => withoutAuthor(o)).map(o => (o && (o as any).op === 'wire' && (o as any).avoid === undefined ? { ...(o as any), avoid: true } : o));
  const summary = C.applyOps(clean as any, author);
  if (summary === null) {
    const d = C.docDiags.peek().slice(-1)[0];
    if (d && d !== lastBefore) {
      throw new RpcError(E_TOOL, d.message, { diags: [d] });
    }
    return { applied: false, summary: 'No change.' };
  }
  const added = C.doc.peek().parts.map(p => p.id).filter(id => !before.has(id));
  const touched = added.length ? added : clean.flatMap((o: any) => o.ids || (o.id ? [o.id] : []));
  const pts = pointsOf(touched);
  const at: Pt | null = pts[0] || (isPt(clean[0]?.a) ? clean[0].a : isPt(clean[0]?.at) ? clean[0].at : null);
  presence(author, summary, at);
  if (following() && pts.length) fn(C, 'viewFocus')?.(touched, author);
  return { applied: true, summary, added };
}

/* ------------------------------------------------------------ simulation helpers */
const WASM = import.meta.glob('../engine/wasm/pkg/bs_wasm.js');
const num = (v: any, d?: number): number | undefined => {
  if (typeof v === 'number') return v;
  if (typeof v === 'string') {
    const m = /^\s*([-+]?[0-9.]+(?:e[-+]?\d+)?)\s*(meg|[fpnumkgt])?/i.exec(v);
    if (m) {
      const mult: Record<string, number> = { f: 1e-15, p: 1e-12, n: 1e-9, u: 1e-6, m: 1e-3, k: 1e3, meg: 1e6, g: 1e9, t: 1e12 };
      return parseFloat(m[1]) * (m[2] ? mult[m[2].toLowerCase()] : 1);
    }
  }
  return d;
};
/** A numeric analysis parameter: absent (undefined / null / "") -> `d`; given but not a number -> an error that names it
 *  (a typo such as stop "1O m" used to run silently with the default, like the CLI and headless MCP before). */
const numP = (p: Json, key: string, d?: number): number | undefined => {
  const v = p?.[key];
  if (v === undefined || v === null || (typeof v === 'string' && !v.trim())) return d;
  const x = num(v, NaN);
  if (typeof x !== 'number' || !Number.isFinite(x)) throw new RpcError(E_PARAMS, `The ${key} parameter is ${JSON.stringify(v)}, not a number. Use a number like 10m, 1u, 4.7k or 1meg.`);
  return x;
};

async function runAnalysis(analysis: string, p: Json): Promise<Json> {
  const json = JSON.stringify(engineInputDoc());
  // Cadence-encrypted models and no PSpice here: the built-in engine runs the parts' fitted models, the reason stays
  // with the result as a warning (as the Simulate button does)
  let fallback: Json | null = null;
  if (D.isDesktop()) {
    try { return await D.simulate(json, analysis, p); } catch (diags: any) {
      const psp = Array.isArray(diags) ? diags.find((x: any) => x?.code === 'E_PSPICE_MISSING') : null;
      if (!psp) throw new RpcError(E_TOOL, diags?.[0] ? `${diags[0].message} ${diags[0].fix}` : String(diags), { diags });
      fallback = { ...psp, severity: 'Warning' };
    }
  }
  const r = await builtIn(analysis, p, json);
  return fallback ? { ...r, diags: [...((r as any).diags ?? []), fallback], note: (fallback as any).message } : r;
}

/** One call of the built-in (WASM) engine in the analysis worker pool, the one the Simulate button uses, so the page stays
 *  alive and Cancel (and the Disconnect button of Connect Claude) answer during a long run. In the browser app a run is also
 *  stopped after 60 s (the pool's workers are terminated, as Cancel does). On the desktop the fallback has no clock. */
export const WASM_WALL_MS = 60_000;
async function inPool(call: 'op' | 'tran' | 'ac' | 'dcSweep' | 'noise' | 'pz' | 'loopgain', args: unknown[]): Promise<Json> {
  if (!Object.values(WASM)[0]) throw new RpcError(E_TOOL, 'simulate in the browser needs the WASM engine: run scripts/build-wasm.ps1, then reload the page.');
  const P = await import('../panels/analysis/pool');
  if (D.isDesktop()) return P.runCall(call, args);
  let timer: ReturnType<typeof setTimeout> | undefined;
  const clock = new Promise<never>((_, rej) => { timer = setTimeout(() => { P.cancelPool(); rej(new RpcError(E_TOOL, `The simulation ran for more than ${WASM_WALL_MS / 1000} seconds and was stopped. Use a shorter stop time, a larger maxStep or fewer points.`)); }, WASM_WALL_MS); });
  try { return await Promise.race([P.runCall(call, args), clock]); } finally { clearTimeout(timer); }
}

/** The browser app refuses a run past these before it starts (the same numbers shape.ts holds a call's named arguments to). */
function webWork(analysis: string, a: { steps?: number; points?: number }) {
  if (D.isDesktop()) return;
  if (analysis === 'tran' && Math.round(a.steps ?? 0) > LIMITS.tranPoints) throw new RpcError(E_PARAMS, `This transient is ${Math.round(a.steps!)} steps (stop / maxStep). The web app allows ${LIMITS.tranPoints}. Use a larger maxStep or a shorter stop.`);
  if (analysis === 'ac' && Math.round(a.points ?? 0) > LIMITS.acPoints) throw new RpcError(E_PARAMS, `This frequency sweep is ${Math.round(a.points!)} points. The web app allows ${LIMITS.acPoints}. Use a smaller ptsPerDec or a narrower band.`);
  if (analysis === 'dc' && Math.round(a.points ?? 0) > LIMITS.dcPoints) throw new RpcError(E_PARAMS, `This DC sweep is ${Math.round(a.points!)} points. The web app allows ${LIMITS.dcPoints}. Use a larger step.`);
}

/** The analysis in the built-in (WASM) engine. */
async function builtIn(analysis: string, p: Json, json: string): Promise<Json> {
  const d = C.doc.peek();
  try {
    switch (analysis) {
      case 'op': return { analysis, ...await inPool('op', [json]) };
      case 'tran': {
        const stop = numP(p, 'stop', d.sim.simulate?.stop as number | undefined);
        if (!stop) throw new RpcError(E_PARAMS, 'tran needs stop in seconds, like "10m", or sim.simulate.stop in the circuit.');
        // no step in the call or the circuit: the Auto maximum step the app's Simulate and the bspice CLI use
        const ms = numP(p, 'maxStep', (d.sim.simulate?.maxStep as number) || undefined) ?? autoStepOf(JSON.parse(json), stop)?.value ?? stop / 1000;
        webWork('tran', { steps: stop / ms });
        return { analysis, ...await inPool('tran', [json, stop, ms]) };
      }
      case 'ac': {
        const f0 = numP(p, 'fStart', 1)!, f1 = numP(p, 'fStop', 1e6)!, ppd = Math.round(numP(p, 'ptsPerDec', 20)!);
        webWork('ac', { points: ppd * Math.max(1, Math.log10(f1 / f0)) });
        return { analysis, ...await inPool('ac', [json, need(p.source, 'source'), f0, f1, ppd]) };
      }
      case 'dc': {
        const a0 = need(numP(p, 'start'), 'start'), a1 = need(numP(p, 'stop'), 'stop'), st = numP(p, 'step', 0.01)!;
        webWork('dc', { points: Math.abs((a1 - a0) / st) });
        return { analysis, ...await inPool('dcSweep', [json, need(p.source, 'source'), a0, a1, st]) };
      }
      case 'noise': return { analysis, ...await inPool('noise', [json, need(p.output ?? p.out, 'output'), String(p.source ?? firstSource(d) ?? need(undefined, 'source')), numP(p, 'fStart', 1), numP(p, 'fStop', 1e6), Math.round(numP(p, 'ptsPerDec', 20)!)]) };
      case 'pz': return { analysis, ...await inPool('pz', [json, need(p.output ?? p.out, 'output'), String(p.source ?? firstSource(d) ?? need(undefined, 'source'))]) };
      case 'loopgain': return { analysis, ...await inPool('loopgain', [json, need(p.at ?? (d.sim as any)?.loopgain?.at, 'at'), numP(p, 'fStart', 10), numP(p, 'fStop', 1e7), Math.round(numP(p, 'ptsPerDec', 20)!)]) };
    }
  } catch (e: any) {
    if (e instanceof RpcError) throw e;
    throw new RpcError(E_TOOL, e?.message || String(e), { diags: e?.diags });
  }
  throw new RpcError(E_PARAMS, `Unknown analysis "${analysis}". Use op, tran, ac, dc, noise, pz or loopgain.`);
}

/** The first independent source of a circuit (the default input of noise and pole-zero, as in the bspice CLI). */
function firstSource(d: { parts: { id: string; type: string }[] }): string | undefined {
  return d.parts.find(x => /^(vsin|vdc|vpulse|isin|idc)$/.test(x.type))?.id;
}

/** What an agent reads from a noise or pole-zero result (no waveform series): the totals and the largest shares, or
 *  the roots; null for other analyses. */
/** What the summary needs beyond the result: the call's settle and stop, the circuit's own stop, and the pins of the
 *  unlabelled nets (from the engine's net map, asked for only when the run names such a net). */
async function summaryOpts(r: Json, p: Json): Promise<SummaryOpts> {
  const o: SummaryOpts = { settle: numP(p, 'settle'), stop: numP(p, 'stop') ?? numP(p, 'tstop'), ownStop: num(C.doc.peek().sim?.simulate?.stop, NaN) };
  if (namesUnlabelled(r)) {
    try {
      const W = await import('../engine/wasm');
      const m: any = W.wasmAvailable() ? await W.loadWasmModule() : null;
      const map = typeof m?.netMap === 'function' ? m.netMap(JSON.stringify(engineInputDoc())) : null;
      if (map?.netPins) o.netPins = map.netPins;
    } catch { /* no net map: the nets keep their N@x,y names */ }
  }
  return o;
}

function noisePzSummary(r: Json): Json | null {
  if (!r) return null;
  if (Array.isArray(r.onoise)) {
    const k = r.f.length;
    const at = [0, Math.floor(k / 2), k - 1].filter((v, i, a) => k && a.indexOf(v) === i).map(i => ({ f: r.f[i], onoise: r.onoise[i], inoise: r.inoise[i], gain: r.gain[i] }));
    return { output: r.output, source: r.source, band: [r.f[0], r.f[k - 1]], onoiseTotal: r.onoise_total, inoiseTotal: r.inoise_total, inputUnit: r.input_unit,
      contributors: (r.contribs ?? []).slice(0, 8).map((c: Json) => ({ part: c.part, type: c.type, total: c.total, sources: (c.sources ?? []).map((g: Json) => ({ name: g.name, total: g.total })) })),
      density: at, noiseless: r.noiseless ?? [], unit: 'densities V/sqrt(Hz) (input in inputUnit/sqrt(Hz)); totals rms over the band' };
  }
  // loop gain: the margins and crossings (panels/analysis/loopGain.ts)
  const lg = loopSummary(r);
  if (lg) return lg;
  if (Array.isArray(r.poles)) return { transfer: r.transfer, poles: r.poles, zeros: r.zeros, gain: r.gain, dcGain: r.dc_gain, check: r.check, unit: 're, im in rad/s; f in Hz; q of complex pairs' };
  return null;
}

/** A finished run as the named measurements read it (the engine's JSON: tran / dc `{t, series}`, ac `{f, series}`, op `{net_names, node_v}`). */
function measureData(r: Json): MData | null {
  if (!r) return null;
  if (Array.isArray(r.f) && Array.isArray(r.series)) return { kind: 'ac', f: r.f, series: r.series.map((s: Json) => ({ name: s.name, magDb: s.mag_db ?? s.magDb ?? [], phaseDeg: s.phase_deg ?? s.phaseDeg ?? [] })) };
  if (Array.isArray(r.t) && Array.isArray(r.series)) return { kind: 'time', x: r.t, series: r.series.map((s: Json) => ({ name: s.name, unit: s.unit ?? '', values: s.values ?? [] })) };
  if (Array.isArray(r.net_names)) {
    const rows: { name: string; value: number; unit: string }[] = [];
    r.net_names.forEach((n: string, i: number) => { if (i > 0 && n) rows.push({ name: `V(${n})`, value: r.node_v[i], unit: 'V' }); });
    (r.part_ids ?? []).forEach((id: string, i: number) => { const c = r.pin_i?.[i]?.[0]; if (typeof c === 'number') rows.push({ name: `I(${id})`, value: c, unit: 'A' }); });
    return { kind: 'op', rows };
  }
  return null;
}
const savedDefs = (): MeasureDef[] => { const m = C.root.peek().measurements; return Array.isArray(m) ? m.filter((x: Json) => x && typeof x.name === 'string' && typeof x.kind === 'string') : []; };
/** `{results, allPass}` of measurement definitions on the last simulate result. */
/** The last result with every probe's signal also under the probe's names (its own and the automatic one, as the views
 *  show them: engine/probeName.ts), so get_waveform and measure take "Gate drive" or "V OUT" as well as V(OUT). A run of
 *  the engine names its signals V(net) / I(part); the probe's series is read out of them as the plot reads it (pickProbes,
 *  ngspice names, a difference probe as V(at) minus V(ref)). */
async function probeAliased(result: Json): Promise<Json> {
  const series: any[] = Array.isArray(result?.series) ? result.series : [];
  if (!series.length) return result;
  const AD = await import('../shell/adapters');
  const d = AD.analysisDoc().doc;
  if (!d.probes.length) return result;
  const P = await import('../panels/analysis/probed');
  const map = await AD.analysisNetMap();
  const have = new Set(series.map(x => String(x.name).toLowerCase()));
  const extra: any[] = [];
  const add = (p: BscProbe, mk: (name: string) => any) => {
    for (const n of [probeName(p), p.label]) if (!have.has(n.toLowerCase())) { have.add(n.toLowerCase()); extra.push(mk(n)); }
  };
  if (Array.isArray(result.f) && series[0]?.mag_db) {
    const { out } = P.pickBodeProbes(series.map(x => ({ name: x.name, magDb: Float64Array.from(x.mag_db), phaseDeg: Float64Array.from(x.phase_deg) })), result.f, d.probes, d, map);
    for (const o of out) { const p = d.probes.find(q => q.label === o.name); if (p) add(p, n => ({ name: n, probe: p.label, mag_db: Array.from(o.magDb), phase_deg: Array.from(o.phaseDeg) })); }
  } else if (Array.isArray(result.t) && series[0]?.values) {
    const { out } = P.pickProbes(series.map(x => ({ name: x.name, unit: x.unit ?? '', values: x.values })), result.t.length, d.probes, d, map);
    for (const o of out) { const p = d.probes.find(q => q.label === o.name); if (p) add(p, n => ({ name: n, probe: p.label, unit: o.unit, values: Array.from(o.values) })); }
  }
  return extra.length ? { ...result, series: [...series, ...extra] } : result;
}

async function evaluateNamed(defs: MeasureDef[]): Promise<Json> {
  const last = lastSimulation.peek();
  if (!last) throw new RpcError(E_TOOL, 'No simulation results yet: call simulate first.');
  const data = measureData(await probeAliased(last.result));
  if (!data) throw new RpcError(E_TOOL, `The last ${last.analysis} run has nothing to measure.`);
  const results = evalAll(defs, data);
  return { results, allPass: allPassOf(results) };
}

function liveProbes(): Record<string, number> {
  const f = S.frame.peek();
  const out: Record<string, number> = {};
  if (!f) return out;
  for (const p of C.doc.peek().probes) {
    // the frame is mapped onto the sheet on screen: its part currents follow that sheet's part order, not the engine's
    try { out[p.label] = S.probeValue(p, f, C.doc.peek()); } catch { /* probe not resolvable */ }
  }
  return out;
}

async function screenshot(p: Json = {}): Promise<Json> {
  // the schematic the user looks at: the mounted editor's GPU + Canvas2D layers composed
  if (p.source !== 'export') {
    const { viewCanvas } = await import('../editor/export');
    const v = viewCanvas();
    if (v && v.width >= 64 && v.height >= 64) return { png: v.toDataURL('image/png'), width: v.width, height: v.height, source: "canvas (the user's view)" };
  }
  // otherwise the editor canvas (never the minimap / plots)
  const canvases = (Array.from(document.querySelectorAll('.bs-editor > canvas, .bs-editor canvas')) as HTMLCanvasElement[])
    .filter(c => !c.closest('.bs-minimap') && !c.classList.contains('bs-gl') && c.width >= 64 && c.height >= 64);
  if (canvases.length && p.source !== 'export') {
    const c = canvases.reduce((a, b) => (b.width * b.height > a.width * a.height ? b : a));
    return { png: c.toDataURL('image/png'), width: c.width, height: c.height, source: 'canvas (the user\'s view)' };
  }
  // the editor is hidden (analysis view, minimised window): render the whole sheet as the PNG export does
  try {
    const { exportPngDataUrl } = await import('../editor/export');
    const png = await exportPngDataUrl(1);
    return { png, source: 'export (whole sheet; the schematic canvas is not visible)' };
  } catch (e: any) {
    throw new RpcError(E_TOOL, `No schematic on screen and the export failed: ${e?.message || e}. Switch to the schematic or split view.`);
  }
}

/* ------------------------------------------------------------ methods */
/** Only the untouched start document (one tab, no file, no parts, not edited) may be replaced by an agent's load. */
const freshStart = () => C.docs.peek().length === 1 && !C.dirty.peek() && !C.filePath.peek() && C.doc.peek().parts.length === 0;
/** How an agent's load opens a document: over the fresh start document, else in a new tab; `newTab` forces either. */
function openRule(p: Json, author: string) {
  const tab = p.newTab ?? !freshStart();
  return (d: any, path: string | null) => (tab ? C.openTab(d, path, author) !== null : C.openDoc(d, path, author));
}
let annId = 0;
const PANELS_SIDE = ['inspector', 'library', 'diagnostics', 'activity', 'console', 'logic'];
const PANELS_SCOPE = ['scope', 'bode', 'fft'];
/** Panels by the shell command that shows them (dock tab, leaving the Analysis view): setting a tab signal alone showed
 *  nothing while the dock was on another tab or hidden. */
const PANEL_CMD: Record<string, string> = { console: 'view.console', diagnostics: 'view.diagnostics', activity: 'view.activity', logic: 'view.logic', scope: 'view.scope', bode: 'view.bode', fft: 'view.fft' };
const DIALOGS = ['examples', 'palette', 'wizard', 'simsetup', 'about', 'shortcuts'];

const methods: Record<string, (p: Json, author: string) => Json | Promise<Json>> = {
  async open_circuit(p, author) {
    // same rule as File > Open: the empty start document is replaced, anything else opens a new tab (an agent
    // never loads over the user's work); newTab: true / false forces it
    const open = openRule(p, author);
    let ok: boolean;
    if (p.json !== undefined) ok = open(p.json, null);
    else if (p.path) {
      const text = await D.readText(String(p.path)).catch((e: any) => { throw new RpcError(E_TOOL, String(e)); });
      ok = open(text, String(p.path));
    } else throw new RpcError(E_PARAMS, 'open_circuit needs path (a .bsc file) or json (a .bsc document).');
    if (!ok) {
      const d = C.docDiags.peek().slice(-1)[0];
      throw new RpcError(E_TOOL, d ? d.message : 'The circuit could not be opened.', { diags: d ? [d] : [] });
    }
    presence(author, `Opened ${p.path || 'a circuit'}`);
    fn(C, 'viewFit')?.();
    return methods.get_circuit({}, author);
  },
  get_circuit() {
    const v = C.view.peek();
    const dd = C.doc.peek();
    // each probe also tells what it measures: quantity v, i or vi (a voltage and a current probe sharing a pair)
    return { path: C.filePath.peek(), dirty: C.dirty.peek(), doc: { ...dd, probes: dd.probes.map(p => ({ ...p, quantity: quantityOf(dd.probes, p) })) }, selection: C.selection.peek(), view: { zoom: v.zoom, center: [v.cx, v.cy] } };
  },
  async save_circuit(p, author) {
    // as File > Save (ED-02, ED-12): only a real location is written without the dialog (an example or a dropped file
    // carries just its file name, which the desktop side would write into its own working folder), and the save marks
    // what it wrote, for the tab it was asked in
    const r = C.root.peek(), tab = C.activeDoc.peek(), cur = C.filePath.peek();
    // the modules kept in their own files are written beside it, as File > Save does: only the top circuit was written
    // and the tab marked saved, so edits made inside such a module were lost on close
    const sheets = C.sheetFilesToSave(r);
    const at = p.path || (cur && /^([a-zA-Z]:|[\\/])/.test(cur) ? cur : undefined);
    const path = await D.saveFile(C.serialize(r), at, `${r.name || 'circuit'}.bsc`).catch((e: any) => { throw new RpcError(E_TOOL, String(e)); });
    if (!path) return { saved: false, reason: 'The user cancelled the Save dialog.' };
    const kept = await C.writeSheetFiles(path, cur, sheets, { read: (_to, circuit, file) => D.readSheetText(circuit, file), write: (to, text, circuit, file) => D.writeSheetText(circuit, file, text).catch((e: any) => { throw new RpcError(E_TOOL, `${path} was saved, but its module file ${to} was not (${e}). The circuit stays marked unsaved.`); }) });
    // a Save As copy never goes over another design's file of the same name
    if (kept.length) throw new RpcError(E_TOOL, `${path} was saved, but not its module files ${kept.join(', ')}: a file of that name exists. Save into another folder.`);
    C.markSaved(path, r, tab);
    presence(author, `Saved ${path}`);
    return { saved: true, path };
  },
  apply: (p, a) => applyAs(p.ops, a),
  async add_part(p, a) {
    const part = withoutAuthor(p);
    // an unknown type would be added as a box the engine refuses later, far from the typo
    const { CATALOG } = await import('../editor/symbols/index');
    if (typeof part.type === 'string' && !CATALOG[part.type]) throw new RpcError(E_PARAMS, `Unknown part type "${part.type}". Call list_parts for the types.`);
    // a catalog model id brings the live-view values fitted from that vendor model, as placing it from the library does
    // (values given in p win)
    if (part.p && typeof part.p.modelId === 'string' && typeof part.type === 'string') {
      const { fitById, modelById } = await import('../panels/library/catalog');
      const f = await fitById(part.type, part.p.modelId);
      if (f) part.p = { ...f.params, ...(Array.isArray(f.pinmap) ? { pinmap: f.pinmap } : {}), ...part.p };
      // no variant given: the one the library places the model as (an op-amp's 5-pin symbol with supplies; the 3-pin
      // default left the vendor model's supply pins on 1 GΩ in Simulate)
      if (part.variant === undefined && part.type !== 'subckt') {
        const [m, { placeAs }] = await Promise.all([modelById(part.type, part.p.modelId), import('../panels/library/fits')]);
        const at = m ? placeAs(m, f ?? undefined) : undefined;
        if (at && at.type === part.type && at.variant) part.variant = at.variant;
        // an id the library no longer lists (a non-part, fragment-params): the fit's variant, as bspice's complete_part does
        else if (!m && f && f.type === part.type && f.variant) part.variant = f.variant === 'vdmos' ? 'power' : f.variant;
      }
      // a vendor subcircuit gets its own pins and part number, as placing it from the library does: without them the box
      // was the default 4-pin "1 2 3 4" X, which Simulate wired to an 8-pin model and the equivalent's pins missed
      if (part.type === 'subckt' && part.p.pinout === undefined) {
        const m = await modelById('subckt', part.p.modelId);
        if (m?.card === 'subckt' && m.pins?.length) {
          const { icPinout } = await import('../panels/library/pinroles');
          part.p = { pinout: icPinout(m.pins), ...(part.p.title === undefined ? { title: m.mpn } : {}), ...part.p };
        }
      }
      // a vendor subcircuit with no fit runs in the live view as its stored equivalent (bspice models equiv), as placing it
      // from the library does; Simulate still runs the vendor model
      if (part.type === 'subckt' && part.p.equiv === undefined) {
        const [{ ensureAllEquivs, lookupIn, partEquiv }, { loadAliases, resolveAlias }] = await Promise.all([import('../panels/library/equivs'), import('../panels/library/aliases')]);
        const aliases = await loadAliases();
        const rec = lookupIn(await ensureAllEquivs(), part.p.modelId, k => resolveAlias(k, aliases));
        if (rec) part.p = { ...part.p, equiv: partEquiv(rec) };
      }
      // no fitted pin map: map the subcircuit's pins by their names (role letters from the model audit, `c b e`,
      // `col base emtr`), as placing it from the library does (ModelDialog), instead of wiring it in node order
      if (part.p.pinmap === undefined && part.type !== 'subckt') {
        const m = await modelById(part.type, part.p.modelId);
        if (m?.card === 'subckt' && m.pins?.length) {
          const { rolePinmap } = await import('../panels/library/pinroles');
          const map = rolePinmap(part.type, typeof part.variant === 'string' ? part.variant : undefined, m.pins);
          if (map) part.p = { ...part.p, pinmap: map };
        }
      }
    }
    return applyAs([{ op: 'add', part }], a);
  },
  add_wire: (p, a) => applyAs([{ op: 'wire', a: needPt(p.a, 'a'), b: needPt(p.b, 'b'), via: p.via, ...(p.avoid === false ? { avoid: false } : {}) }], a),
  set_param: (p, a) => applyAs([{ op: 'set', id: need(p.id, 'id'), key: need(p.key, 'key'), value: p.value }], a),
  delete: (p, a) => applyAs([{ op: 'del', ids: idList(p.ids) }], a),
  move: (p, a) => applyAs([{ op: 'move', ids: idList(p.ids), dx: p.dx || 0, dy: p.dy || 0 }], a),
  select(p, author) {
    const ids = idList(p.ids);
    C.select(ids, author);
    presence(author, `Selected ${ids.join(', ')}`, pointsOf(ids)[0]);
    return { selection: C.selection.peek() };
  },
  view_focus(p, author) {
    if (!following()) return { applied: false, reason: 'The user turned off Follow AI. Their view stays where it is.' };
    const target = p.ids?.length ? p.ids : p.points;
    if (!target?.length) throw new RpcError(E_PARAMS, 'view_focus needs ids (element ids) or points ([x, y] grid points).');
    C.viewFocus(target, author);
    presence(author, 'Looking at ' + (p.ids?.join(', ') || 'points'));
    return { applied: true };
  },
  view_set(p, author) {
    if (!following()) return { applied: false, reason: 'The user turned off Follow AI. Their view stays where it is.' };
    const v = C.view.peek();
    C.viewSet(typeof p.zoom === 'number' ? p.zoom : v.zoom, isPt(p.center) || Array.isArray(p.center) ? p.center : [v.cx, v.cy]);
    presence(author, 'Moved the view');
    return { applied: true };
  },
  async open_panel(p, author) {
    const name = String(need(p.name, 'name')).toLowerCase();
    const { runCommand } = await import('../shell/commands');
    if (PANEL_CMD[name]) runCommand(PANEL_CMD[name]);
    else if (name === 'inspector') {
      // shown even when the user hid it (Ctrl+Shift+B): the answer says it opened
      U.showPane('side');
      if (U.viewMode.peek() === 'analysis') U.viewMode.value = 'schematic';
      requestAnimationFrame(() => document.querySelector('.insp-panel')?.scrollIntoView({ block: 'nearest' }));
    } else if (name === 'library') {
      // bspice mcp advertises it: the part library pane, shown even when hidden (Ctrl+B), beside the schematic
      U.showPane('lib');
      if (U.viewMode.peek() === 'analysis') U.viewMode.value = 'schematic';
    } else if (DIALOGS.includes(name)) U.openDialog(name as any);
    else throw new RpcError(E_PARAMS, `Unknown panel "${name}". Panels: ${[...PANELS_SIDE, ...PANELS_SCOPE, ...DIALOGS].join(', ')}.`);
    presence(author, `Opened ${name}`);
    return { opened: name };
  },
  set_mode(p, author) {
    const mode = String(need(p.mode, 'mode'));
    if (!['schematic', 'analysis', 'split'].includes(mode)) throw new RpcError(E_PARAMS, `Unknown mode "${mode}". Use schematic, analysis or split.`);
    U.viewMode.value = mode as any;
    presence(author, `Switched to ${mode} view`);
    return { mode };
  },
  async show_trace(p, author) {
    const label = String(need(p.probe, 'probe'));
    const pr = C.doc.peek().probes.find(x => x.label === label);
    if (!pr) throw new RpcError(E_TOOL, `No probe labelled "${label}". Probes: ${C.doc.peek().probes.map(x => x.label).join(', ') || 'none (add one with apply {op:"probe"})'}.`);
    const custom = fn(U, 'showTrace') || fn(S, 'showTrace');
    if (custom) custom(label);
    (await import('../shell/commands')).runCommand('view.scope');
    presence(author, `Showing ${label}`, (pr as any).at || null);
    return { shown: label };
  },
  annotate(p, author) {
    const at = needPt(p.at, 'at');
    const text = String(need(p.text, 'text'));
    const custom = fn(C, 'annotate');
    if (custom) custom(at, text, author);
    const a = { id: ++annId, at, text, author, time: Date.now() };
    annotations.value = [...annotations.peek(), a];
    try { U.showToast(`${agentName(author)}: ${text}`); } catch { /* */ }
    presence(author, `Note: ${text}`, at);
    return { id: a.id };
  },
  run_live(p, author) {
    needParts();
    if (typeof p.speed === 'number') S.setSpeed(p.speed);
    S.play();
    presence(author, 'Started the live simulation');
    return { running: true, speed: S.speed.peek() };
  },
  pause(_p, author) {
    S.pause();
    presence(author, 'Paused the live simulation');
    return { running: false, t: S.time.peek() };
  },
  async simulate(p, author) {
    needParts();
    const analysis = String(p.analysis || 'op').toLowerCase();
    presence(author, `Running ${analysis}`);
    const params = withoutAuthor(p);
    delete params.analysis;
    const result = await runAnalysis(analysis, params);
    lastSimulation.value = { analysis, result, author, time: Date.now() };
    const series = Array.isArray(result?.series) ? result.series.map((s: any) => s.name) : undefined;
    const np = noisePzSummary(result);
    if (np) return { analysis, ...np, diags: result?.diags || [] };
    if (!['op', 'tran', 'ac', 'dc'].includes(analysis)) return { analysis, signals: series, points: (result?.t || result?.f || []).length, measurements: measure(result), diags: result?.diags || [] };
    return { ...simSummary({ ...result, analysis }, await summaryOpts(result, p)), diags: result?.diags || [] };
  },
  async get_measurements(p) {
    const last = lastSimulation.peek();
    const out: Json = { live: { t: S.time.peek(), probes: liveProbes() }, last: last ? { analysis: last.analysis, measurements: measure(Array.isArray(p.names) ? await probeAliased(last.result) : last.result, p.names) } : null };
    // names the last run does not have came back as an empty object without a word (same as headless MCP now)
    if (last && Array.isArray(p.names)) {
      const have = Object.keys(out.last.measurements).map(k => k.toLowerCase());
      const missing = p.names.map((n: any) => String(n)).filter((n: string) => !have.includes(n.toLowerCase()));
      if (missing.length) { out.missing = missing; out.note = `No signal named ${missing.join(', ')} in the last run. Signals: ${(last.result?.series || []).map((s: any) => s.name).join(', ')}.`; }
    }
    // the circuit's saved named measurements with PASS / FAIL, when there are any and the last run has data for them
    const defs = savedDefs();
    if (last && defs.length) { try { const n = await evaluateNamed(defs); out.named = n.results; out.allPass = n.allPass; } catch { /* the last run has nothing to measure */ } }
    return out;
  },
  measure(p, author) {
    const defs: MeasureDef[] = Array.isArray(p.measurements) ? p.measurements.map((m: Json, i: number) => {
      if (!m || typeof m.kind !== 'string') throw new RpcError(E_PARAMS, `measurements[${i}] needs a kind, for example "rise".`);
      return { ...m, name: typeof m.name === 'string' && m.name ? m.name : `${m.kind}${m.signal ? ` of ${m.signal}` : ''}` } as MeasureDef;
    }) : savedDefs();
    if (!defs.length) throw new RpcError(E_PARAMS, 'No measurements. Pass `measurements`, or save some in the Measurements panel of the Analysis view.');
    if (p.save === true) {
      if (!Array.isArray(p.measurements)) throw new RpcError(E_PARAMS, '`save` needs `measurements` to save.');
      applyAs([{ op: 'doc', key: 'measurements', value: defs }], author);
    }
    presence(author, `Measuring ${defs.length} value${defs.length === 1 ? '' : 's'}`);
    return evaluateNamed(defs);
  },
  async tolerance(p, author) {
    needParts();
    const A = await import('../panels/analysis/state');
    const AD = await import('../shell/adapters');
    const TOL = await import('../panels/analysis/tolerance');
    const base = String(p.analysis ?? 'tran').toLowerCase();
    if (!['tran', 'ac', 'dc', 'op'].includes(base)) throw new RpcError(E_PARAMS, `Unknown analysis "${base}". Use tran, ac, dc or op.`);
    const mode = String(p.mode ?? 'mc').toLowerCase();
    if (!['mc', 'worst'].includes(mode)) throw new RpcError(E_PARAMS, `Unknown mode "${mode}". Use mc or worst.`);
    const runs = Math.round(numP(p, 'runs', 200)!), seed = Math.round(numP(p, 'seed', 1)!);
    if (mode === 'mc' && !(runs >= 1 && runs <= TOL.MAX_RUNS)) throw new RpcError(E_PARAMS, `runs must be between 1 and ${TOL.MAX_RUNS}, got ${runs}.`);
    if (!(seed >= 0)) throw new RpcError(E_PARAMS, `seed must be 0 or more, got ${seed}.`);
    if (A.analysisBusy.peek()) throw new RpcError(E_TOOL, 'A simulation is already running in the window. Wait for it to finish or cancel it.');
    // the call's settings replace the setup tabs for this run only (the circuit's saved setup is not touched)
    const before = A.analysisParams.peek(), s = (k: string) => (p[k] === undefined || p[k] === null ? undefined : String(p[k]));
    const pick = (obj: Record<string, string | undefined>) => Object.fromEntries(Object.entries(obj).filter(([, v]) => v !== undefined)) as Record<string, string>;
    const next = {
      ...before,
      tran: { ...before.tran, ...pick({ stop: s('stop'), maxStep: s('maxStep'), start: s('start') }) },
      ac: { ...before.ac, ...pick({ source: s('source'), fStart: s('fStart'), fStop: s('fStop'), ppd: s('ptsPerDec') }) },
      dc: { ...before.dc, ...pick({ source: s('source'), start: s('start'), stop: s('stop'), step: s('step') }) },
      tol: { ...before.tol, base, mode, runs: String(runs), seed: String(seed), metric: s('metric') ?? '' },
    };
    A.analysisParams.value = next;
    A.analysisKind.value = 'tol';
    AD.setMeasureOverride(Array.isArray(p.measurements) ? p.measurements.map((m: Json) => ({ ...m, name: m.name || `${m.kind}${m.signal ? ` of ${m.signal}` : ''}` })) : null);
    presence(author, `Running a ${mode === 'worst' ? 'worst case' : `Monte Carlo of ${runs} runs`}`);
    try {
      (await import('../shell/reveal')).revealResults();
      await A.runCurrentAnalysis();
    } finally { AD.setMeasureOverride(null); A.analysisParams.value = before; }
    if (A.analysisError.peek()) throw new RpcError(E_TOOL, A.analysisError.peek()!);
    const r = A.analysisResult.peek();
    if (!r || r.kind !== 'tol') throw new RpcError(E_TOOL, 'The tolerance analysis did not finish.');
    return { ...TOL.reportJson(r.tol), analysis: base };
  },
  /** The analysis once per circuit temperature, or per corner of supply and temperature: run in the window as a
   *  parameter step (the Analysis view overlays the runs), each run's signals and named measurements returned. */
  async temp_sweep(p, author) {
    needParts();
    const A = await import('../panels/analysis/state');
    const MP = await import('../panels/measure/MeasurePanel');
    const base = String(p.analysis ?? 'tran').toLowerCase();
    if (base === 'noise') throw new RpcError(E_PARAMS, 'Noise over temperature runs headless only: bspice noise x.bsc --output OUT --temp -40,25,85, or temp_sweep with the app closed and BSPICE_PORT=1.');
    if (!['tran', 'ac', 'dc', 'op'].includes(base)) throw new RpcError(E_PARAMS, `Unknown analysis "${base}". Use op, tran, ac, dc or noise.`);
    if (A.analysisBusy.peek()) throw new RpcError(E_TOOL, 'A simulation is already running in the window. Wait for it to finish or cancel it.');
    const list = (v: Json): string | undefined => (Array.isArray(v) ? v.join(', ') : v === undefined || v === null ? undefined : String(v));
    const c = p.corners, corners = c === true || typeof c === 'string' || (!!c && typeof c === 'object');
    const supply = c && typeof c === 'object' ? String(c.supply ?? '') : typeof c === 'string' ? c.split('=')[0].trim() : '';
    const supplyValues = c && typeof c === 'object' ? list(c.values) ?? '' : typeof c === 'string' && c.includes('=') ? c.split('=')[1].trim() : '';
    const before = A.analysisParams.peek(), s = (k: string) => (p[k] === undefined || p[k] === null ? undefined : String(p[k]));
    const pick = (obj: Record<string, string | undefined>) => Object.fromEntries(Object.entries(obj).filter(([, v]) => v !== undefined)) as Record<string, string>;
    // the call's settings replace the setup tabs for this run only (the circuit's saved setup is not touched)
    A.analysisParams.value = {
      ...before,
      tran: { ...before.tran, ...pick({ stop: s('stop'), maxStep: s('maxStep'), start: base === 'tran' ? s('start') : undefined }) },
      ac: { ...before.ac, ...pick({ source: s('source'), fStart: s('fStart'), fStop: s('fStop'), ppd: s('ptsPerDec'), out: s('out') }) },
      dc: { ...before.dc, ...pick({ source: s('source'), start: base === 'dc' ? s('start') : undefined, stop: base === 'dc' ? s('stop') : undefined, step: s('step') }) },
      step: { ...before.step, mode: corners ? 'corners' : 'temp', temps: list(p.temps) ?? '-40, 25, 85', supply, supplyValues, base, signal: '' },
    };
    A.analysisKind.value = 'step';
    presence(author, corners ? 'Running the corners of supply and temperature' : 'Running a temperature sweep');
    try {
      (await import('../shell/reveal')).revealResults();
      await A.runCurrentAnalysis();
    } finally { A.analysisParams.value = before; }
    if (A.analysisError.peek()) throw new RpcError(E_TOOL, A.analysisError.peek()!);
    const r = A.analysisResult.peek();
    if (!r) throw new RpcError(E_TOOL, 'The sweep did not finish.');
    const defs: MeasureDef[] = Array.isArray(p.measurements) ? p.measurements.map((m: Json) => ({ ...m, name: m.name || `${m.kind}${m.signal ? ` of ${m.signal}` : ''}` })) : savedDefs();
    const stat = (v: ArrayLike<number>) => { let lo = Infinity, hi = -Infinity, sum = 0, n = 0; for (let i = 0; i < v.length; i++) { const x = v[i]; if (!isFinite(x)) continue; lo = Math.min(lo, x); hi = Math.max(hi, x); sum += x; n++; } return n ? { final: v[v.length - 1], min: lo, max: hi, mean: sum / n } : null; };
    const runs = MP.dataOf(r).map(({ label, data }) => {
      const signals: Json = {};
      if (data.kind === 'time') for (const x of data.series) signals[x.name] = stat(x.values);
      else if (data.kind === 'ac') for (const x of data.series) signals[x.name] = { gainDbFirst: x.magDb[0], gainDbLast: x.magDb[x.magDb.length - 1], maxDb: stat(x.magDb)?.max };
      else for (const x of data.rows) signals[x.name] = x.value;
      return { label, signals, ...(defs.length && data.kind !== 'op' ? { named: evalAll(defs, data) } : {}) };
    });
    return { analysis: base, sweep: corners ? 'corners' : 'temperature', runs, mode: 'app' };
  },
  async get_waveform(p) {
    const last = lastSimulation.peek();
    if (!last) throw new RpcError(E_TOOL, 'No simulation results yet: call simulate first.');
    const name = String(need(p.name, 'name'));
    // (a probe's own name or its automatic one finds its signal too)
    const series: any[] = (await probeAliased(last.result))?.series || [];
    const s = series.find(x => String(x.name).toLowerCase() === name.toLowerCase());
    if (!s) throw new RpcError(E_TOOL, `No signal "${name}" in the last ${last.analysis} run. Signals: ${series.map(x => x.name).join(', ')}.`);
    const x: number[] = last.result.t || last.result.f || [];
    const max = Math.max(2, Math.floor(Number(p.maxPoints) || 500));
    if (p.from !== undefined && p.to !== undefined && !(p.from < p.to)) throw new RpcError(E_PARAMS, `get_waveform: \`from\` (${p.from}) must be below \`to\` (${p.to}).`);
    if (x.length && ((p.from !== undefined && p.from > x[x.length - 1]) || (p.to !== undefined && p.to < x[0]))) throw new RpcError(E_PARAMS, `get_waveform: the window lies outside the run, which spans ${x[0]} to ${x[x.length - 1]}.`);
    const idx = x.map((_, i) => i).filter(i => (p.from === undefined || x[i] >= p.from) && (p.to === undefined || x[i] <= p.to));
    // at most `max` samples, the first and the last of the window always among them
    const pick: number[] = idx.length <= max ? idx : Array.from({ length: max }, (_, j) => idx[Math.min(idx.length - 1, Math.floor((j * (idx.length - 1)) / (max - 1)))]);
    if (s.values) return { name: s.name, unit: s.unit, x: pick.map(i => x[i]), y: pick.map(i => s.values[i]) };
    return { name: s.name, f: pick.map(i => x[i]), magDb: pick.map(i => s.mag_db[i]), phaseDeg: pick.map(i => s.phase_deg[i]) };
  },
  async get_energy(p) {
    // where the power goes in the live simulation: the Energy view's loss ledger (ui/src/editor/energy.ts)
    // a word or number that is not one of the documented values is an error, not a silent default
    const modeName = String(p.mode ?? 'average').toLowerCase();
    if (!['average', 'instant'].includes(modeName)) throw new RpcError(E_PARAMS, `Unknown mode "${p.mode}". Use average or instant.`);
    const average = modeName !== 'instant';
    const ms = Math.max(0, Math.min(5000, numP(p, 'windowMs', 800)!));
    const limit = Math.max(1, Math.min(500, Math.round(numP(p, 'limit', 40)!)));
    if (!S.frame.peek()) throw new RpcError(E_TOOL, 'No live frame yet: open a circuit with a ground and a source, or call run_live.');
    const L = await sampleEnergy(average ? ms : 60, average);
    if (!L) throw new RpcError(E_TOOL, 'The engine produced no frame in the sampling window: it is halted, or the page is hidden. Call get_diags.');
    const running = S.running.peek() && !S.halted.peek();
    return {
      t: L.t, mode: L.mode, running, windowMs: average && running ? ms : 0,
      measurable: L.measurable, reason: L.reason,
      // an average that cannot be trusted at this timebase gives no figures, only the residual and the energy held
      input: L.measurable ? L.input : null, load: L.measurable ? L.load : null, loss: L.measurable ? L.loss : null, switching: L.measurable ? L.switching : null, stored: L.measurable ? L.stored : null,
      residual: L.residual, residualRel: L.residualRel, balanced: L.balanced,
      efficiency: L.measurable ? L.efficiency : null, gross: L.gross, energy: L.energy, check: L.check, unread: L.unread,
      parts: L.measurable ? L.rows.slice(0, limit).map(r => ({ id: r.id, type: r.type, role: r.role, p: r.p, ...(r.sw !== undefined ? { switching: r.sw } : {}), heat: r.role === 'loss' ? Math.max(0, r.p) + (r.sw ?? 0) : r.role === 'cap' || r.role === 'ind' ? Math.max(0, r.loss) : 0, loss: r.loss, stored: r.stored, energy: r.energy })) : [],
      partsTotal: L.rows.length,
      note: L.efficiency === null && !L.rows.some(r => r.role === 'load') ? 'No load is marked, so there is no efficiency. Name the load resistor RL, or set its parameter load to true.' : undefined,
    };
  },
  get_diags: () => ({ diags: S.diags.peek() }),
  screenshot: p => screenshot(p),

  /* ---------------- custom symbols and parts (AG12 ops, docs/SYMBOL_FORMAT.md, docs/BSPART.md) */
  create_symbol: (p, a) => applyAs([{ op: 'create_symbol', symbol: need(p.symbol, 'symbol'), replace: !!p.replace }], a),
  create_part(p, a) {
    if (p.bspart !== undefined) return applyAs([{ op: 'create_part', bspart: p.bspart, replace: !!p.replace }], a);
    // legacy {path, part}: the hub writes the file itself
    throw new RpcError(E_METHOD, 'create_part with {path, part} is answered by the server.');
  },
  place_part: (p, a) => applyAs([{ op: 'place_part', partRef: String(need(p.partRef ?? p.ref, 'partRef')), at: p.at, rot: p.rot, mirror: p.mirror, id: p.id, p: p.p }], a),
  'parts.list': p => partsList(p),
  parts_list: p => partsList(p),
  'parts.get': p => partsGet(p),
  parts_get: p => partsGet(p),
  model_info: p => modelInfoTool(p),
  'model.info': p => modelInfoTool(p),
  'symbols.list': p => symbolsList(p),
  symbols_list: p => symbolsList(p),
  get_engine_input: () => ({ path: C.filePath.peek(), doc: engineInputDoc() }),

  /* ---------------- examples, import, analyses, report, verification */
  async open_example(p, author) {
    // like open_circuit: the empty start document is replaced, the user's work never is (newTab forces either)
    const want = String(need(p.path ?? p.name, 'path or name')).toLowerCase();
    const list: { path: string; name: string }[] = D.isDesktop() ? await D.listExamples() : (await import('../panels/examples/data')).examples.peek();
    const e = list.find(x => x.path.toLowerCase() === want) || list.find(x => x.path.replace(/\\/g, '/').toLowerCase().endsWith('/' + want.replace(/\\/g, '/')))
      || list.find(x => x.name.toLowerCase() === want) || list.find(x => x.path.toLowerCase().endsWith('/' + want + '.bsc'));
    if (!e) throw new RpcError(E_TOOL, `No example "${p.path ?? p.name}". Call list_examples for the names and paths (${list.length} examples).`);
    if (D.isDesktop()) {
      // An unsaved copy (no file path): binding the shipped example as the document's file made Save / save_circuit
      // and the file watcher write to the example itself.
      const text = await D.readText(e.path).catch((err: any) => { throw new RpcError(E_TOOL, String(err)); });
      if (!openRule(p, author)(text, null)) {
        const dg = C.docDiags.peek().slice(-1)[0];
        throw new RpcError(E_TOOL, dg ? dg.message : 'The example could not be opened.', { diags: dg ? [dg] : [] });
      }
      presence(author, `Opened example ${e.name}`);
      fn(C, 'viewFit')?.();
      return methods.get_circuit({}, author);
    }
    const d = await import('../panels/examples/data');
    await d.openExample(e as any, !(p.newTab ?? !freshStart()));
    presence(author, `Opened example ${e.name}`);
    return methods.get_circuit({}, author);
  },
  async import_file(p, author) {
    const { importFile } = await import('../import/index');
    const opts = { flat: !!p.flat, addSupplies: p.addSupplies !== false };
    let src: any;
    if (p.path) {
      if (!D.isDesktop()) throw new RpcError(E_TOOL, 'import_file with a path needs the desktop app. In the browser, pass name + base64 or content.');
      src = { name: String(p.path).split(/[\\/]/).pop(), path: String(p.path), bytes: [] };
    } else if (p.name && (p.base64 || p.content || p.text)) {
      // `content` is the text form the tool list offers (the desktop server's upload argument), `text` its older name
      const bytes = p.base64 ? Uint8Array.from(atob(String(p.base64)), c => c.charCodeAt(0)) : new TextEncoder().encode(String(p.content ?? p.text));
      src = { name: String(p.name), bytes };
    } else throw new RpcError(E_PARAMS, 'import_file needs a path, or name + base64 or content.');
    let r;
    try { r = await importFile(src, opts); } catch (e: any) { throw new RpcError(E_TOOL, e?.message || String(e), { diags: e?.diags }); }
    if (p.open !== false) {
      if (!openRule(p, author)(r.doc, null)) throw new RpcError(E_TOOL, C.docDiags.peek().slice(-1)[0]?.message || 'The imported circuit could not be opened.');
      fn(C, 'viewFit')?.();
      presence(author, `Imported ${src.name}`);
    }
    return { opened: p.open !== false, name: r.name, report: r.report, diags: r.diags, counts: { parts: r.doc?.parts?.length ?? 0, wires: r.doc?.wires?.length ?? 0 } };
  },
  async run_analysis(p, author) {
    const analysis = String(p.analysis || 'tran').toLowerCase();
    if (!['op', 'tran', 'ac', 'dc', 'noise', 'pz', 'loopgain'].includes(analysis)) throw new RpcError(E_PARAMS, `Unknown analysis "${analysis}". Use op, tran, ac, dc, noise, pz or loopgain.`);
    presence(author, `Running ${analysis} in the Analysis view`);
    const A = await import('../panels/analysis/state');
    const { runAnalysis: shellRun } = await import('../shell/adapters');
    const kind = (analysis === 'loopgain' ? 'loop' : analysis) as 'op' | 'tran' | 'ac' | 'dc' | 'noise' | 'pz' | 'loop';
    for (const k of ['stop', 'maxStep', 'fStart', 'fStop', 'ptsPerDec', 'start', 'step']) numP(p, k); // a typo is an error, not a default
    const cur = { ...A.analysisParams.peek()[kind] };
    // a misnamed parameter is an error (a call that said `kind: "ac"` ran the default analysis without a word)
    const known = new Set(['analysis', 'all', 'stop', 'maxStep', 'start', 'step', 'source', 'fStart', 'fStop', 'ptsPerDec', 'out', 'output', 'settle', ...Object.keys(cur)]);
    for (const k of Object.keys(withoutAuthor(p))) {
      if (!known.has(k)) throw new RpcError(E_PARAMS, `run_analysis has no parameter "${k}".${['kind', 'type', 'mode', 'analysisType', 'sim'].includes(k) ? ' The analysis is named by "analysis" (op, tran, ac, dc, noise, pz or loopgain).' : ''} It takes: analysis, all, ${[...known].filter(x => x !== 'analysis' && x !== 'all').join(', ')}.`);
    }
    // all: every signal of the run instead of the probed ones (the plot the user sees keeps showing the probes)
    const all = p.all === true || p.all === 'true';
    for (const [k, v] of Object.entries(withoutAuthor(p))) if (k !== 'analysis' && k !== 'all' && k !== 'settle' && v !== undefined && v !== null) cur[k === 'ptsPerDec' ? 'ppd' : k === 'output' ? 'out' : k] = String(v);
    A.analysisParams.value = { ...A.analysisParams.peek(), [kind]: cur };
    A.analysisKind.value = kind;
    if (following()) (await import('../shell/reveal')).revealResults();
    A.analysisBusy.value = true;
    let r: any;
    try { r = await shellRun(kind, cur, A.analysisParams.peek().tran, A.extraProbes.peek(), { all }); }
    catch (e: any) { throw new RpcError(E_TOOL, `${analysis} failed: ${e?.message || e}`, { diags: C.docDiags.peek().filter(d => d.source === 'native' || d.source === 'wasm-analysis') }); }
    finally { A.analysisBusy.value = false; }
    A.analysisResult.value = r;
    const result = shellToEngine(analysis, r, all);
    lastSimulation.value = { analysis, result, author, time: Date.now() };
    const np = noisePzSummary(result);
    if (np) return { analysis, shown: true, elapsedMs: Math.round(r.elapsedMs ?? 0), ...np };
    const none = analysis !== 'op' && !all && !(result.series || []).length;
    // the summary keys of simulate (simSummary.ts) next to this tool's own
    const sum = simSummary({ ...result, analysis }, await summaryOpts(result, p));
    return { analysis, shown: true, elapsedMs: Math.round(r.elapsedMs ?? 0), synthetic: !!r.synthetic, signals: (result.series || []).map((s: any) => s.name), points: (result.t || result.f || []).length, measurements: sum.measurements ?? measure(result),
      ...(sum.currents ? { currents: sum.currents } : {}), ...(sum.netNames ? { netNames: sum.netNames } : {}), ...(sum.unit ? { unit: sum.unit } : {}), ...(sum.note ? { note: sum.note } : {}),
      ...(r.missing?.length ? { missing: r.missing } : {}), ...(none ? { note: 'The circuit has no probes. Add some with the apply op "probe", or pass all: true for every voltage and current.' } : {}) };
  },
  async get_report(p, author) {
    if (!D.isDesktop()) throw new RpcError(E_TOOL, 'get_report needs the desktop app, `bspice mcp` or `bspice report <file.bsc>`.');
    const { invoke } = await import('@tauri-apps/api/core');
    const html = await invoke<string>('report', { json: JSON.stringify(engineInputDoc()), path: C.filePath.peek() ?? undefined, out: p.out ?? undefined, fftProbe: p.fftProbe ?? undefined }).catch((e: any) => { throw new RpcError(E_TOOL, String(e)); });
    presence(author, 'Generated the circuit report');
    return { out: p.out ?? null, bytes: html.length, text: htmlText(html, Number(p.maxChars) || 12000), ...(p.html ? { html } : {}) };
  },
  async verify_circuit(_p, author) {
    if (!D.isDesktop()) throw new RpcError(E_TOOL, 'verify_circuit needs the desktop app, `bspice mcp` or `bspice verify <file.bsc>`.');
    const { invoke } = await import('@tauri-apps/api/core');
    presence(author, 'Verifying against ngspice');
    return invoke('verify_circuit', { json: JSON.stringify(engineInputDoc()), path: C.filePath.peek() ?? undefined }).catch((e: any) => { throw new RpcError(E_TOOL, String(e)); });
  },
};

/* ------------------------------------------------------------ library and engine-input helpers */
/** The document the engines run: the root, flattened when it has sheets, extra package pins of custom symbols tied by labels. */
export function engineInputDoc(): any {
  const r = C.root.peek();
  return hasSheets(r) ? flatten(r).doc : withAuxLabels(r);
}

async function userLib() { return import('../editor/userlib'); }
function itemSummary(it: any) {
  return { id: it.id, kind: it.kind, source: it.source, file: it.file, name: it.name, description: it.description, type: it.type, variant: it.variant, symbol: it.symbol, error: it.error };
}
async function partsList(p: Json) {
  const L = await userLib();
  if (!L.userLibReady.peek()) await L.loadUserLibrary();
  const q = String(p.query || '').toLowerCase();
  const kind = p.kind === 'symbol' ? 'symbol' : p.kind === 'all' ? null : 'part';
  const items = L.userParts.peek().filter(it => (!kind || it.kind === kind) && (!p.source || it.source === p.source)
    && (!q || [it.name, it.file, it.description, it.type].some(s => String(s || '').toLowerCase().includes(q))));
  return { location: L.userLibLocation.peek(), parts: items.map(itemSummary), docParts: Object.keys((C.root.peek() as any).partDefs || {}) };
}
async function partsGet(p: Json) {
  const L = await userLib();
  if (!L.userLibReady.peek()) await L.loadUserLibrary();
  const ref = String(need(p.id ?? p.ref ?? p.partRef, 'id'));
  const it = L.userParts.peek().find(x => x.id === ref || x.file === ref) || L.findUserPart(ref);
  if (it) return { ...itemSummary(it), data: it.data };
  const def = Object.entries((C.root.peek() as any).partDefs || {}).find(([k]) => k.toLowerCase() === ref.toLowerCase());
  if (def) return { id: 'doc:' + def[0], kind: 'part', source: 'document', name: def[0], data: def[1] };
  throw new RpcError(E_TOOL, `No part "${ref}" in the user library, parts/library or this document. Call parts.list to see the ids.`);
}
/** Key figures of a placed part (`part`: its id) or of a catalog model (`id`: catalog id or part number). `measure: true` runs
 *  the bench in the desktop app when the catalog stores no result for the model (it can take a minute). */
async function modelInfoTool(p: Json) {
  const store = await import('../panels/library/figureStore');
  const kf = await import('../panels/library/keyfigures');
  let d: Awaited<ReturnType<typeof store.descOfPart>> = null;
  // a bypassed part keeps its model, but the simulation leaves it out: the answer says so (editor/bypass.ts)
  let bypass: Json = {};
  let matchedBy: Json = {};
  if (p.part !== undefined) {
    const part = C.doc.peek().parts.find(x => x.id === String(p.part));
    if (!part) throw new RpcError(E_TOOL, `No part "${String(p.part)}" in the open circuit. Call get_circuit for the ids.`);
    const by = bypassOf(part);
    if (by) bypass = { bypass: by, bypassNote: `${part.id} is bypassed (${by}): the simulation ${by === 'short' ? 'joins its two pins with a wire and leaves the part out' : 'leaves it out'}. Its figures below are the model's, not the circuit's.` };
    d = await store.descOfPart(part);
    if (!d) throw new RpcError(E_TOOL, `${part.id} has no vendor model, so it has no key figures. Assign one from the library first.`);
  } else {
    const q = String(need(p.id ?? p.mpn ?? p.query ?? p.modelId, 'id'));
    const cat = await import('../panels/library/catalog');
    await cat.loadCatalog();
    for (const k of kf.FIGURE_KINDS) {
      const s = await store.loadStored(k);
      if (s && s[q]) { d = { id: q, kind: k, mpn: q }; break; }
    }
    if (!d) {
      await cat.ensureAll();
      const ql = q.toLowerCase();
      const hit = cat.models.peek().find(m => (m.id === q || m.mpn.toLowerCase() === ql) && (!p.kind || m.kind === p.kind));
      d = hit ? store.descOfModel(hit) : null;
    }
    if (!d) {
      // no exact name: a plain part number finds the vendor models (library/partname.ts, as `bspice models info`)
      const { findPart } = await import('../panels/library/partname');
      const ph = findPart(cat.models.peek().filter(m => m.id && kf.FIGURE_KINDS.includes(m.kind) && (!p.kind || m.kind === p.kind)).map(m => ({ id: m.id, mpn: m.mpn, kind: m.kind, mfr: m.mfr, status: m.status })), q);
      if (ph?.choose) return { query: q, matches: 0, needsChoice: true, message: ph.note, candidates: ph.hits.map(h => ({ id: h.id, mpn: h.mpn, kind: h.kind, manufacturer: h.mfr })) };
      const hit = ph && cat.models.peek().find(m => m.id === ph.hits[0].id);
      if (hit) { d = store.descOfModel(hit); matchedBy = { matchedBy: ph!.note }; }
    }
    if (!d) throw new RpcError(E_TOOL, `No model "${q}" with key figures in the catalog. Search by catalog id or part number.`);
  }
  if (p.measure === true) await store.measureNow(d);
  const st = await store.figuresFor(d);
  return {
    id: d.id, mpn: d.mpn, kind: d.kind, storedBenchResults: st.stored, encrypted: st.encrypted, canMeasure: st.canMeasure,
    ...(st.failure ? { failure: st.failure } : {}),
    keyFigures: st.set ?? null, lines: st.set ? st.set.figures.map(f => kf.figureLine(f)) : [],
    datasheetCheck: await (async () => { const ds = await import('../panels/library/dsCheckStore'); await ds.ensureChecks(); return ds.checkForAgent(ds.checkOfId(d!.id)) ?? null; })(),
    ...bypass, ...matchedBy,
  };
}
async function symbolsList(p: Json) {
  const L = await userLib();
  if (!L.userLibReady.peek()) await L.loadUserLibrary();
  const docSyms = Object.values((C.root.peek() as any).symbols || {}).map((s: any) => ({ id: s.id, name: s.name, pins: (s.pins || []).length, source: 'document' }));
  const lib = L.userParts.peek().filter(it => it.symbol).map(it => ({ id: it.symbol, name: it.kind === 'symbol' ? it.name : `${it.name} (part symbol)`, file: it.file, source: it.source, error: it.error }));
  const out: Json = { symbols: [...docSyms, ...lib] };
  if (p.builtin) out.builtin = (await import('../editor/symbols/index')).allSymbols();
  return out;
}

/** shell AnalysisResult -> the engine result shape (`t`/`f` + `series`) used by measure / get_waveform. */
function shellToEngine(analysis: string, r: any, wantAll = false): Json {
  if (r?.kind === 'op') return { analysis, rows: r.op.rows };
  // noise and pole-zero back in the engine's JSON shape (bs_engine::noise::NoiseResult, pz::PzResult)
  if (r?.kind === 'noise') {
    const n = r.noise, a = (x: ArrayLike<number>) => Array.from(x);
    return { analysis, f: a(n.f), output: n.output, source: n.source, input_unit: n.inputUnit, onoise: a(n.onoise), inoise: a(n.inoise), gain: a(n.gain), onoise_total: n.onoiseTotal, inoise_total: n.inoiseTotal,
      contribs: n.parts.map((c: any) => ({ part: c.name, type: c.type, density: a(c.density), total: c.total, total_in: c.totalIn, sources: c.sources.map((g: any) => ({ name: g.name, density: a(g.density), total: g.total })) })), noiseless: n.noiseless };
  }
  if (r?.kind === 'loop') return { analysis, ...loopToJson(r.loop) };
  if (r?.kind === 'pz') { const z = r.pz; return { analysis, transfer: z.transfer, output: z.output, source: z.source, poles: z.poles, zeros: z.zeros, gain: z.gain, dc_gain: z.dcGain, check: z.check }; }
  // the probed signals, like the plot; with `all`, the probes first, then every other signal of the run
  const withAll = (shown: any[], all: any[] | undefined) => wantAll ? [...shown, ...(all ?? []).filter(a => !shown.some(s => s.name === a.name))] : shown;
  if (r?.kind === 'ac') return { analysis, f: Array.from(r.bode.f), series: withAll(r.bode.series, r.bode.all).map((s: any) => ({ name: s.name, mag_db: Array.from(s.magDb), phase_deg: Array.from(s.phaseDeg) })) };
  // a long run's every-signal copy is on its own, coarser time axis (the lowest and highest value of each slice): apart
  if (wantAll && r.waves.allT) return { analysis, t: Array.from(r.waves.t), series: r.waves.series.map((s: any) => ({ name: s.name, unit: s.unit, values: Array.from(s.values) })),
    all_t: Array.from(r.waves.allT), all: (r.waves.all ?? []).map((s: any) => ({ name: s.name, unit: s.unit, values: Array.from(s.values) })),
    all_note: 'all: every signal as the lowest and highest value of each time slice of all_t (the run was too long to keep every step); series: the probes at every step.' };
  return { analysis, t: Array.from(r.waves.t), series: withAll(r.waves.series, r.waves.all).map((s: any) => ({ name: s.name, unit: s.unit, values: Array.from(s.values) })) };
}

/** Readable text of an HTML report (styles, scripts and embedded images dropped), at most `max` chars. */
function htmlText(html: string, max: number): string {
  const t = html.replace(/<(style|script)[\s\S]*?<\/\1>/gi, ' ').replace(/<svg[\s\S]*?<\/svg>/gi, ' [schematic] ').replace(/<img[^>]*>/gi, ' [image] ')
    .replace(/<\/(p|h\d|tr|li|div)>/gi, '\n').replace(/<br\s*\/?>/gi, '\n').replace(/<[^>]+>/g, ' ').replace(/&nbsp;/g, ' ').replace(/&amp;/g, '&').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&#39;/g, "'").replace(/&quot;/g, '"')
    .replace(/[ \t]+/g, ' ').replace(/\n\s*/g, '\n').trim();
  return t.length > max ? t.slice(0, max) + ' …(truncated)' : t;
}

async function handle(req: AgentRequest): Promise<{ result?: Json; error?: Json }> {
  // own keys only: `constructor` / `toString` / `__proto__` are not methods
  const m = Object.prototype.hasOwnProperty.call(methods, req.method) ? methods[req.method] : undefined;
  // list_examples, list_parts, create_part and unknown methods: the hub answers natively.
  if (!m) return { error: { code: E_METHOD, message: `The window does not implement ${req.method}.` } };
  if (req.author?.startsWith('ai:')) U.agentSeen.value = true;
  // The user pressed Take over: refuse AI requests until the block expires (read-only queries still answer).
  const blocked = (U as any).isAIBlocked?.() as boolean | undefined;
  const readOnly = /^(get_|list_|screenshot|parts[._]|symbols[._])/.test(req.method);
  if (blocked && !readOnly) {
    const until = Number((U as any).aiBlockedUntil?.peek?.() || 0);
    const secs = Math.max(1, Math.ceil((until - Date.now()) / 1000));
    // -32001 as since 0.2 (agents rely on it); `data.reason` tells it from "not authenticated" (docs/AGENT_API.md, Errors)
    return { error: { code: -32001, message: `user took over: ${req.method} refused, retry in ${secs} s or ask the user.`, data: { reason: 'took_over', retry_s: secs } } };
  }
  try {
    return { result: (await m(req.params || {}, req.author || 'ai:agent')) ?? null };
  } catch (e: any) {
    if (e instanceof RpcError) return { error: { code: e.code, message: e.message, data: e.data } };
    console.error(`agent bridge: ${req.method} failed`, e);
    return { error: { code: -32603, message: `${req.method} failed in the window: ${e?.message || e}` } };
  }
}

/* ------------------------------------------------------------ transports */
let emitFn: (event: string, data: Json) => void = () => {};

function wireEvents() {
  C.onChange(e => {
    // a different document: the last run belongs to the old one (get_measurements / get_waveform would answer with its data;
    // the headless server drops its results in open_circuit the same way)
    if (e.kind === 'load') lastSimulation.value = null;
    emitFn('circuit.changed', { ops: e.ops, author: e.author, kind: e.kind, history: !!e.history });
  });
  fn(C, 'onActivity')?.((a: any) => emitFn('activity', { author: a.author, summary: a.summary, partIds: a.partIds, time: a.time }));
  let first = true;
  effect(() => { const ids = C.selection.value; if (!first) emitFn('selection.changed', { ids }); });
  let viewTimer: ReturnType<typeof setTimeout> | null = null;
  effect(() => {
    const v = C.view.value;
    if (first) return;
    if (viewTimer) clearTimeout(viewTimer);
    viewTimer = setTimeout(() => emitFn('view.changed', { zoom: v.zoom, center: [v.cx, v.cy] }), 150);
  });
  effect(() => {
    const running = S.running.value, halted = S.halted.value;
    if (!first) emitFn('sim.state', { running, halted, t: S.time.peek(), speed: S.speed.peek(), engine: S.engineName.peek() });
  });
  effect(() => { const d = S.diags.value; if (!first) emitFn('sim.diags', { diags: d }); });
  let lastFrame = 0;
  effect(() => {
    const f = S.frame.value;
    const now = performance.now();
    if (!f || first || now - lastFrame < 100) return; // 10 Hz
    lastFrame = now;
    emitFn('sim.frame', { t: f.t, probes: liveProbes() });
  });
  first = false;
}

async function startTauri() {
  const { listen } = await import('@tauri-apps/api/event');
  const { invoke } = await import('@tauri-apps/api/core');
  let emitWarned = false;
  emitFn = (event, data) => {
    invoke('agent_emit', { event, data }).catch(e => { if (!emitWarned) { emitWarned = true; console.warn(`agent bridge: events to AI agents are failing (${event}): ${e}`); } });
  };
  // the open file was deleted or moved away on disk (watcher.rs `file://removed`, HX4-15): the circuit stays open, now
  // unsaved, so closing asks first and Save writes it back to the same place
  await listen<{ path: string }>('file://removed', ev => {
    const open = C.filePath.peek();
    if (!open || !D.eventIsForFile(ev.payload.path, open, open)) return;
    C.markUnsaved();
    try { U.showToast(`${open.split(/[\\/]/).pop()} was deleted or moved on disk. It stays open here, unsaved. Save writes it back to ${open}.`, 12000, { kind: 'warn' }); } catch { /* ui.ts not loaded */ }
  });
  await listen<AgentRequest>('agent://request', async ev => {
    const r = await handle(ev.payload);
    // A result the IPC cannot carry (a cyclic object, a BigInt) used to leave the agent waiting for its timeout:
    // answer with the reason instead.
    invoke('agent_reply', { rid: ev.payload.rid, result: r.result ?? null, error: r.error ?? null }).catch(err => {
      console.error('agent_reply failed', err);
      invoke('agent_reply', { rid: ev.payload.rid, result: null, error: { code: -32603, message: `${ev.payload.method}: the window could not send its answer (${err?.message || err}).` } })
        .catch(e2 => console.error('agent_reply (error answer) failed too', e2));
    });
  });
  // External writes to the open file (an agent editing the .bsc, a text editor, git) reload in place.
  let unwatch: (() => void) | null = null;
  let watchSeq = 0;
  effect(() => {
    const path = C.filePath.value;
    unwatch?.(); unwatch = null;
    const mine = ++watchSeq;
    // a bare file name (an opened example, a dropped file) is no file on disk: watching and re-reading it (SH-10) would
    // load whatever file of that name sits in the app's working folder over the circuit
    if (!path || !/^([a-zA-Z]:|[\\/])/.test(path)) return;
    // The watcher follows exactly this file (one watch at a time), and our own saves are filtered out in Rust.
    // `mine`: a watch that finished starting after the file changed again must not replace the newer one's handle.
    // a late event of the file watched before (the watcher waits before it reads) must not land in the tab switched to
    D.watchFile(path, (text, evPath) => { if (D.eventIsForFile(evPath, path, C.filePath.peek())) C.diskChanged(text, path); }, msg => {
      try { U.showToast(`${path} changed on disk but could not be reloaded: ${msg}`); } catch { /* ui.ts not loaded */ }
    }).then(u => {
      if (mine !== watchSeq) { u(); return; }
      unwatch = u;
      // a tab switched to (or a file reopened) may have changed on disk while it was not watched: the watch follows one
      // file, so an agent's edit to a background tab's file was never seen and the next Save overwrote it
      D.readText(path).then(text => { if (mine === watchSeq && C.filePath.peek() === path) C.diskLookedAt(text, path); }).catch(() => { /* gone: Save says so */ });
    }).catch(e => {
      console.warn(`File watch for ${path} not started: ${e}`);
      try { U.showToast(`Changes made to ${path} outside BetterSPICE will not reload automatically: ${e}`); } catch { /* ui.ts not loaded */ }
    });
  });
  window.addEventListener('beforeunload', () => emitFn('bridge.closed', {}));
  bridgeState.value = { ...bridgeState.peek(), transport: 'tauri', connected: true };
  emitFn('bridge.ready', { title: document.title });
}

function startRelay() {
  const host = location.hostname;
  if (host !== 'localhost' && host !== '127.0.0.1') return;
  let off = false;
  try { off = localStorage.getItem('bspice.agentRelay') === 'off'; } catch { /* storage blocked */ }
  if (off) return;
  const port = (() => {
    let raw: string | null = null;
    try { raw = localStorage.getItem('bspice.agentPort'); } catch { /* storage blocked */ }
    const n = Number(raw);
    // an out-of-range value made new WebSocket() throw and the relay silently never connected
    if (raw !== null && !(Number.isInteger(n) && n > 0 && n < 65536)) { console.warn(`bspice.agentPort=${raw} is not a TCP port; using 47800`); return 47800; }
    return n || 47800;
  })();
  let delay = 3000;
  let ws: WebSocket | null = null;
  // B7: every failed attempt makes the browser itself log "WebSocket connection … failed"; page code cannot silence
  // that line, so the relay tries rarely. After 2 misses in a row (the page load and 3 s later) it stops trying on a timer and tries once more when the
  // window gets focus, at most every `wakeGap` (60 s, doubling after each failed wake up to 15 min). Its own console
  // note is written once per page session.
  let misses = 0, lastTry = 0, sleeping = false, wakeGap = 60000, noted = false;
  const wake = () => { if (sleeping && !ws && Date.now() - lastTry > wakeGap) { sleeping = false; connect(); } };
  window.addEventListener('focus', wake);
  const connect = () => {
    lastTry = Date.now();
    // the relay needs the token from every page, the dev server's origin included
    let token: string | null = null;
    try { token = localStorage.getItem('bspice.agentToken'); } catch { /* storage blocked */ }
    try { ws = new WebSocket(`ws://127.0.0.1:${port}/ui${token ? `?token=${encodeURIComponent(token)}` : ''}`); } catch (e) { console.warn(`agent relay: cannot connect to ws://127.0.0.1:${port}/ui: ${e}`); return; }
    ws.onopen = () => {
      delay = 3000; misses = 0; wakeGap = 60000;
      bridgeState.value = { ...bridgeState.peek(), transport: 'relay', connected: true };
      emitFn('bridge.ready', { title: document.title });
    };
    ws.onmessage = async m => {
      let msg: Json;
      try { msg = JSON.parse(String(m.data)); } catch { return; }
      if (msg.method && msg.id !== undefined) {
        const r = await handle({ rid: msg.id, method: msg.method, params: msg.params, author: msg.author || 'ai:agent' });
        ws?.send(JSON.stringify({ jsonrpc: '2.0', id: msg.id, ...(r.error ? { error: r.error } : { result: r.result ?? null }) }));
      }
    };
    ws.onclose = ev => {
      bridgeState.value = { ...bridgeState.peek(), connected: false };
      ws = null;
      // a relay that was there and went away is retried as before (backing off); one that never answered sleeps
      if (!ev.wasClean && ++misses >= 2) {
        if (!noted) { noted = true; console.info(`agent relay: no \`bspice serve\` answers on ws://127.0.0.1:${port}/ui; trying again now and then when this window gets focus`); }
        if (misses > 2) wakeGap = Math.min(wakeGap * 2, 15 * 60000); // a failed wake: wait longer before the next one
        sleeping = true;
        return;
      }
      setTimeout(connect, delay);
      delay = Math.min(delay * 2, 60000); // relay not running: back off quietly
    };
  };
  emitFn = (event, data) => { if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ jsonrpc: '2.0', method: event, params: data })); };
  connect();
}

let started = false;
/** Start the bridge (idempotent). Called on import. */
export function startBridge() {
  if (started || typeof window === 'undefined') return;
  started = true;
  wireEvents();
  if (D.isDesktop()) startTauri().catch(e => {
    console.error('agent bridge (desktop) failed to start', e);
    bridgeState.value = { ...bridgeState.peek(), transport: 'tauri', connected: false };
    try { U.showToast(`The AI control API could not connect to this window: ${e?.message || e}`); } catch { /* ui.ts not loaded */ }
  });
  else startRelay();
}

/** For tests and the console: run a control-API method as an agent would. */
export function callAsAgent(method: string, params: Json = {}, agent = 'console') {
  return handle({ rid: 0, method, params, author: `ai:${agent}` });
}

startBridge();
