// Live engine state: running, speed, time, latest frame, traces, diagnostics. Owned by the editor agent (AG4).
// The engine follows the document through circuit.onChange: params -> setParam (no restart), topology -> edit (state kept).
// The engine itself runs in a Web Worker (engine/live: LiveCore in live.worker.ts; on the UI thread only when a worker
// cannot start): it advances as fast as the requested speed needs (up to a whole core), samples the scope and logic
// analyzer after every chunk and posts one frame per animation frame. This thread only renders: it copies each frame
// into persistent arrays (no per-frame allocation), derives wire currents and publishes the signals below.
import { bypassOf } from '../editor/bypass';
import { liveFaults, withFaults } from './liveFault';
import { dragRampSpans } from './dragRamp';
import { isNoteCode } from '../editor/diagtag';
import { TraceRecord } from './trace-record';
import { signal, computed, batch, effect, untracked } from '@preact/signals';
import type { BscDoc, BscPart, BscProbe, Diag, Frame, Pt } from '../engine/types';
import { pkey, sheetPinAt } from '../engine/types';
import { wireCurrents, buildTopology } from '../engine/topology';
import { devicePinNames } from '../editor/symbols';
import { probeValue as probeValueOf, probePin, probeUnit as probeUnitOf, isQtyProbe } from '../engine/probe';
import { wasmAvailable, loadWasmModule } from '../engine/wasm';
import { LiveClient } from '../engine/live/client';
import { nativeBase } from '../engine/live/native';
import { browserLiveBase } from '@/shell/browserMode';
import { isDesktop } from '../agent/desktop';
import { PARK_MAX, type CoreInfo, type FrameMsg, type FromCore, type LiveQuality, type SamplerSpec, type SnapMsg, type SnapsMsg, type ToCore } from '../engine/live/protocol';
import { doc, root, sheetPath, docDiags, topology, onChange, applyOps, activeDoc, docs, tool, setTool, pushDocDiag, type Author } from './circuit';
import { flatten, hasSheets, pathPrefix, withAuxLabels, MAX_SHEET_DEPTH, type FlatResult } from '../editor/flatten';
import { digitalReset, digitalRow, digitalEdges, digitalPoints, digitalTick, digital, logicNetSpecs, digitalNetEdges, type DigitalState } from '../logic/digital';
import { pushConsole, showToast, viewMode } from './ui';
import { modelDiags } from './modelDiags';
import { IS_WEB_APP } from '@/web/mode';
import { webGenericNotice } from '@/panels/library/noticeText';
import { onDebugMsg, debugReset } from '../engine/mcuDebug';
import type { DbgCmd, DbgMsg } from '../engine/mcuDebugTypes';

export interface LiveFrame extends Frame {
  /** wire currents, index = doc.wires index, positive from end a to end b */
  wireI: Float64Array<ArrayBufferLike>;
  /** increments on every new frame */
  seq: number;
  /** current into each module pin of the sheet on screen ("x,y" of the pin -> A): what flows from outside into the box */
  pinCur?: Map<string, number>;
}

export interface Traces { probes: BscProbe[]; record: TraceRecord; window: number; version: number }

/* ------------------------------------------------------------ signals */
export const running = signal(true);
/** simulated seconds per wall second */
export const speed = signal(doc.peek().sim.speed || 0.01);
export const time = signal(0);
export const dt = signal(doc.peek().sim.dt || 20e-6);
/** the circuit's own live max step; `dt` differs from it while the live view steps finer or coarser for the timebase */
export const dtBase = signal(0);
/** simulated seconds the live view covers per real second, measured every half second while it runs (0: not yet) */
export const liveRate = signal(0);
/** mean engine step the live view really took over the last half second (circuit time / accepted steps, from the frames'
 *  steps and simAdv), 0 until measured. The banner compares it with the max step: far below it, the circuit's own
 *  switching edges set the step and a raised max step buys nothing. */
export const liveMeanDt = signal(0);
/** Live view quality (engine/live/core.ts): exact by default every session, never saved in a circuit. balanced raises
 *  the live step to keep the timebase, fast also holds sine sources too fast for it at their average. */
export const liveQuality = signal<LiveQuality>('exact');
/** what Fast holds at its average now (ids and real frequency) and the frequency limit; empty in Exact and Balanced */
export const liveSimplified = signal<{ list: { id: string; freq: number }[]; above: number }>({ list: [], above: 0 });
/** latest frame, updated every animation frame while running (canvas reads it with .peek()). Its typed arrays are
 *  reused and refilled in place from frame to frame: copy values that must outlive the frame. */
export const frame = signal<LiveFrame | null>(null);
/** same frame, updated at most 30 times per second (for panels and tables) */
export const frameSlow = signal<LiveFrame | null>(null);
/** The frame the readouts show (Measurements, the inspector, the values on the canvas's probe tags): a copy of the
 *  live frame `readoutHz` times a second (Measurements header; READOUT_EVERY_FRAME: every frame the UI gets). */
export const frameRead = signal<LiveFrame | null>(null);
export const readoutHz = signal(10);
export const READOUT_EVERY_FRAME = 1000;
/** Run time the scope's playhead points at while paused (set by the scope dock), else null. */
export const scrubTime = signal<number | null>(null);
/** engine steps since the previous published frame */
export const stepsPerFrame = signal(0);
export const usPerStep = signal(0);
export const fps = signal(0);
export const engineName = signal<'js' | 'wasm'>('js');
/** the WASM engine's calls run natively in the desktop app (heavy circuits, engine/live/native.ts) */
export const engineNative = signal(false);
/** true when the engine cannot advance (errors in diags) */
export const halted = signal(false);
/** true when the engine cannot keep up with the requested speed */
export const lagging = signal(false);
/** Newton iterations in the last step */
export const iterations = signal(0);
/** 'worker' when the engine runs in a Web Worker, 'inline' when it shares the UI thread */
export const engineThread = signal<'worker' | 'inline'>('inline');

const loadDiags = signal<Diag[]>([]);
const runDiags = signal<Diag[]>([]);

/** W_GMIN_SHUNT ("net N (R1 pin 2) has no determined voltage") is stated once, when the engine first meets the net. It stays
 *  true only while that net keeps its members: an edit that joins the net to something ends the warning (it used to stay
 *  until the circuit was reloaded). The net's members are noted when the warning arrives. */
const gminNet = new WeakMap<Diag, string>();
function gminMembers(d: Diag): string | null {
  // the message names the members of the net in one bracket: "(UA2 pin in+, UB2 pin in+)"; the first one finds the net
  const m = /\((\S+) pin ([^,)]+)/.exec(d.message);
  if (!m) return null;
  const part = engineDoc.parts.find(p => p.id === m[1]);
  if (!part) return null;
  const pin = /^\d+$/.test(m[2]) ? Number(m[2]) - 1 : devicePinNames(part).indexOf(m[2]);
  const t = buildTopology(engineDoc), net = t.pinNets[engineDoc.parts.indexOf(part)]?.[pin];
  return net === undefined || pin < 0 ? null : (t.netMembers[net] || []).join('|');
}
/** `fresh` after `kept`, without a diagnostic `kept` already says (the engine states the same warning again after an edit). */
function addDiags(kept: Diag[], fresh: Diag[]): Diag[] {
  const key = (d: Diag) => `${d.code}|${d.parts.join(',')}|${d.message}`;
  const have = new Set(kept.map(key));
  return [...kept, ...fresh.filter(d => !have.has(key(d)) && have.add(key(d)))];
}
function tagGmin(d: Diag): Diag {
  if (d.code === 'W_GMIN_SHUNT') { const k = gminMembers(d); if (k !== null) gminNet.set(d, k); }
  return d;
}
/** A kept run-time warning about parts that are all gone from the circuit (a blown fuse that was then deleted) ends. */
function partsGone(d: Diag): boolean {
  return d.parts.length > 0 && !d.parts.some(id => engineDoc.parts.some(p => p.id === id));
}
/** A diagnostic whose message names a part that is no longer in the circuit ("R3 pin 2", "U1 internal node pole"):
 *  the engine's W_GMIN_SHUNT can carry a neighbour, or no part at all, in `parts`, so `partsGone` alone kept it after the
 *  part it is really about was deleted. Ids inside sub-sheets (with a "/") are left to the next load. */
function namesGonePart(d: Diag): boolean {
  const ids = new Set<string>();
  for (const m of d.message.matchAll(/\b([A-Za-z][\w.-]*) (?:pin \S+|internal node)/g)) if (!m[1].includes('/')) ids.add(m[1]);
  if (!ids.size) return false;
  const have = new Set(engineDoc.parts.map(p => p.id));
  return [...ids].some(id => !have.has(id) && /\d/.test(id));
}
function gminStale(d: Diag): boolean {
  if (d.code !== 'W_GMIN_SHUNT') return false;
  const was = gminNet.get(d);
  return was !== undefined && gminMembers(d) !== was;
}
const engineDiags = signal<Diag[]>([]);
/** Standing overstress warnings (a part over a rating, a diode across a source) from the live readings: state/overstress.ts. */
export const stressDiags = signal<Diag[]>([]);
/** Every diagnostic: editor (file / op), engine load (pre-solve checks), runtime (E_NEWTON, ...). Exact engine messages. */
// W_DC_CYCLE ("no stable DC state, use a transient analysis") describes the starting point of the run. In the live view the run
// IS a transient, so for every astable, relaxation oscillator or switcher the badge, the tag on the part and its fix were noise
// (about one example in twenty opened with Diagnostics 1). It stays on a DC operating point or sweep, whose notes come with the result.
/** One warning per source Fast holds at its average: tagged on the part and listed in Diagnostics while it lasts. */
const hz = (v: number) => { for (const [m, s] of [[1e9, 'G'], [1e6, 'M'], [1e3, 'k']] as [number, string][]) if (v >= m) return `${Number((v / m).toPrecision(3))} ${s}Hz`; return `${Number(v.toPrecision(3))} Hz`; };
const fastDiags = computed<Diag[]>(() => liveSimplified.value.list.map(x => ({
  severity: 'warning' as const, code: 'W_LIVE_FAST', parts: [x.id], at: [], time: null, source: 'editor',
  message: `${x.id} (${hz(x.freq)}) is held at its average in the live view: Live quality Fast drops sine sources above ${hz(liveSimplified.value.above)} at this timebase so the view keeps up. Its waveform, and what it drives, are not shown as they are.`,
  fix: 'Set Live quality to Exact (next to the timebase), or lower the timebase. Simulate (F5) always runs the full circuit.',
})));
/** One note per kind and part set: a note about how a part ran (W_TRAP_GEAR "Solver ringing damped", a converted model,
 *  a Gear re-run) comes from every run that saw it (Simulate, each live engine), each naming its own time, and they
 *  piled up as tags over the part. The newest stands. */
function onePerNote(list: Diag[]): Diag[] {
  const key = (d: Diag) => `${d.code}|${[...d.parts].sort().join(',')}`;
  const last = new Map<string, number>();
  list.forEach((d, i) => { if (isNoteCode(d.code)) last.set(key(d), i); });
  return last.size ? list.filter((d, i) => !isNoteCode(d.code) || last.get(key(d)) === i) : list;
}
/** Web app: a part whose vendor model is not in the web app has its own notice (web/vendorModels.ts); the engine's
 *  "accurate-only ... Simulate runs it in ngspice" for the same part would say something the web app cannot do. */
const webModelParts = (): Set<string> => IS_WEB_APP ? new Set(modelDiags.value.filter(d => d.code === 'W_WEB_MODEL' || d.code === 'W_WEB_ENCRYPTED' || d.code === 'W_WEB_USERSUB').flatMap(d => d.parts)) : new Set();
export const diags = computed<Diag[]>(() => {
  const skip = webModelParts();
  return onePerNote([...docDiags.value, ...engineDiags.value, ...loadDiags.value, ...runDiags.value, ...modelDiags.value, ...stressDiags.value, ...fastDiags.value]
    .filter(d => d.code !== 'W_DC_CYCLE' && !(skip.size && (d.code === 'E_MODEL' || d.code === 'W_LIVE_GENERIC' || d.code === 'W_NO_MODEL') && d.parts.some(id => skip.has(id))))
    .map(d => IS_WEB_APP ? webGenericNotice(d) : d));
});

/** Scope rows per real second, whatever the zoom or the window: what is recorded does not depend on what is shown
 *  (state/trace-record). The zoom only chooses how much of it is read back. */
const ROWS_MAX = 60_000;
export const traces = signal<Traces>({ probes: doc.peek().probes, record: new TraceRecord(doc.peek().probes.length), window: (doc.peek().sim.speed || 0.01) * 6, version: 0 });
/** Windows the zoomed scope panes show or are about to pan to, oldest first, in scope x (the newest sample at 0): the
 *  scope reads these at full detail and the rest of the run coarsely. Empty when nothing is zoomed. */
export const scopeFocus = signal<[number, number][]>([]);
/** Rows of the whole shown range, or of a zoomed window (a read costs this much whatever the run's length). */
export const VIEW_COARSE = 4096;
export const VIEW_FOCUS = 6144;
/** Bounded copy of the recording over `r` (scope x; null: the window while running, the whole run while paused), at
 *  full detail if at most `budget` rows lie in it, for what needs samples rather than a picture: spectrum, statistics,
 *  CSV. Values are by probe, in the order of traces.probes. */
export function traceSlice(r: [number, number] | null, budget: number): { x: Float64Array; v: Float64Array[]; tEnd: number } {
  const t = traces.peek(), rec = t.record, tEnd = rec.newest;
  const a = r ? r[0] + tEnd : running.peek() ? tEnd - t.window : -Infinity, b = r ? r[1] + tEnd : Infinity;
  const w = rec.view([{ a, b, budget }], tEnd, true);
  return { x: w.x, v: w.v, tEnd };
}

/* ------------------------------------------------------------ engine (worker) */
let seq = 0;
let wireBuf: Float64Array = new Float64Array(0);
let nextSample = 0;
let lastSlow = 0;
let lastTraceSig = 0;
let stepsTotal = 0, engineWallTotal = 0;
/** Engine steps since start (benchmarks). */
export function totalSteps() { return stepsTotal; }
/** Wall ms the engine spent advancing since start (benchmarks: engine core load = delta / elapsed). */
export function engineWallMs() { return engineWallTotal; }

/** The document the engine runs: the root, flattened when it has sheets. */
let engineDoc: BscDoc = root.peek();
let flat: FlatResult | null = null;
let flatIndex = new Map<string, number>();
function engineInput(r: BscDoc): BscDoc {
  if (hasSheets(r)) {
    flat = flatten(r);
    refusedSheets(flat.refused, flat.deep);
    flatIndex = new Map(flat.doc.parts.map((p, i) => [p.id, i]));
    engineDoc = withFaults(flat.doc);
  } else { flat = null; engineDoc = withFaults(withAuxLabels(r)); refusedSheets([], []); }
  return engineDoc;
}

/** A sheet whose id would read as a path, or that sits deeper than MAX_SHEET_DEPTH levels, is left out of the flat
 *  circuit, as bs-engine refuses it (hier.rs): the diagnostic says so while it lasts. */
function refusedSheets(ids: string[], deep: string[]) {
  const said = (m: string) => m.startsWith('Sheet ') && m.endsWith('left out of the simulation.');
  const msgs = [...ids.map(id => `Sheet id "${id}" holds a slash, colon or backslash: the sheet is left out of the simulation.`),
    ...deep.map(id => `Sheet ${id} is nested more than ${MAX_SHEET_DEPTH} levels deep: the sheet is left out of the simulation.`)];
  const old = docDiags.peek().filter(d => d.code === 'E_MODEL' && said(d.message));
  if (old.some(d => !msgs.includes(d.message))) docDiags.value = docDiags.peek().filter(d => !(d.code === 'E_MODEL' && said(d.message) && !msgs.includes(d.message)));
  for (const message of msgs) if (!old.some(d => d.message === message)) pushDocDiag({ severity: 'error', code: 'E_MODEL', message, fix: message.startsWith('Sheet id "') ? 'Give the sheet an id of letters and digits (S1).' : 'Move the contents of that sheet into its parent sheet.', parts: [], at: [], time: null, source: 'editor' });
}

/** Mirror of the engine's latest frame (raw, engine doc order); arrays persist until the topology changes. */
let info: CoreInfo | null = null;
let raw: Frame & { pinFlat: Float64Array } = { t: 0, nodeV: new Float64Array(0), pinI: [], pinFlat: new Float64Array(0), netOfPoint: new Map() };
let rawValid = false;
let runnable = false;
let curChannels: CoreInfo['channels'] = null;
function applyInfo(i: CoreInfo) {
  info = i;
  runnable = i.runnable;
  curChannels = i.channels;
  const nPins = i.pinOff[i.pinOff.length - 1] || 0;
  const pinFlat = new Float64Array(nPins);
  const pinI: Float64Array[] = [];
  for (let k = 0; k + 1 < i.pinOff.length; k++) pinI.push(pinFlat.subarray(i.pinOff[k], i.pinOff[k + 1]));
  raw = { t: raw.t, nodeV: new Float64Array(i.nNodes), pinI, pinFlat, netOfPoint: new Map(i.netOfPoint), extra: undefined };
  rawValid = false;
}

/** Engine frame mapped onto the sheet being viewed (identity for the root). */
function viewFrame(f: Frame): Frame {
  const path = sheetPath.peek();
  if (!flat || !path.length) return f;
  const prefix = pathPrefix(path), off = flat.offsets.get(prefix);
  if (!off) return { ...f, netOfPoint: new Map(), pinI: doc.peek().parts.map(p => p.pins.map(() => NaN)) };
  const net = new Map<string, number>();
  for (const k of topology.peek().netOf.keys()) {
    const [x, y] = k.split(',').map(Number);
    const n = f.netOfPoint.get(pkey(x + off[0], y + off[1]));
    if (n !== undefined) net.set(k, n);
  }
  const pinI = doc.peek().parts.map(p => { const i = flatIndex.get(prefix + p.id); return i !== undefined && f.pinI[i] ? f.pinI[i] : p.pins.map(() => 0); });
  const extra: Record<string, Record<string, number>> = {};
  if (f.extra) for (const p of doc.peek().parts) { const e = f.extra[prefix + p.id]; if (e) extra[p.id] = e; }
  return { ...f, netOfPoint: net, pinI, extra };
}

/** Pin nets of every flat part (engine net ids, -1 where a pin touches nothing the engine knows), cached per net map. */
const flatPinNets = new WeakMap<Map<string, number>, Int32Array[]>();
function pinNetsOfFlat(r: Frame): Int32Array[] {
  let a = flatPinNets.get(r.netOfPoint);
  if (!a) { a = flat!.doc.parts.map(p => Int32Array.from(p.pins, q => r.netOfPoint.get(pkey(q[0], q[1])) ?? -1)); flatPinNets.set(r.netOfPoint, a); }
  return a;
}
/** Indices into the flat parts of everything inside the module whose instance prefix is `cp` ("S1/", "S1/S2/"). */
const flatUnder = new WeakMap<object, Map<string, number[]>>();
function partsUnder(cp: string): number[] {
  let m = flatUnder.get(flat!.doc);
  if (!m) flatUnder.set(flat!.doc, m = new Map());
  let l = m.get(cp);
  if (!l) { l = []; flat!.doc.parts.forEach((p, i) => { if (p.id.startsWith(cp)) l!.push(i); }); m.set(cp, l); }
  return l;
}
/** Current that flows into the parts inside module `cp` from engine net `n` (what comes in through the pins on that net). */
function currentIntoModule(cp: string, n: number, r: Frame): number {
  const nets = pinNetsOfFlat(r);
  let sum = 0;
  for (const i of partsUnder(cp)) {
    const pi = r.pinI[i], pn = nets[i];
    if (!pi) continue;
    for (let j = 0; j < pn.length; j++) if (pn[j] === n) sum += pi[j] || 0;
  }
  return sum;
}
/** Voltage and current into a pin of a module, from the engine's latest frame whatever sheet is on screen. `parentPath`
 *  is the sheet path of the document that holds the module's box. Null while there is no frame or the pin is not in the
 *  engine's netlist. The current is what flows from the outside into the module through every pin that reaches the same
 *  net inside (pins tied to one net inside share one value). */
export function modulePinLive(parentPath: { id: string }[], sheetId: string, at: Pt): { v: number; i: number; net: number } | null {
  if (!flat || !rawValid) return null;
  const prefix = parentPath.map(p => p.id + '/').join(''), off = flat.offsets.get(prefix);
  if (!off) return null;
  const n = raw.netOfPoint.get(pkey(at[0] + off[0], at[1] + off[1]));
  if (n === undefined) return null;
  return { v: raw.nodeV[n], i: currentIntoModule(prefix + sheetId + '/', n, raw), net: n };
}

/** Current into each sheet pin of the viewed doc: what flows from the outside into the box through the pin (the sum of
 *  the pin currents of the parts inside, on the pin's net). Pins tied by a port or by a net label alike, nested modules
 *  included. */
function sheetPinCurrents(raw: Frame): Map<string, number> | undefined {
  const d = doc.peek();
  if (!flat || !d.sheets || !d.sheets.length) return undefined;
  const prefix = pathPrefix(sheetPath.peek()), off = flat.offsets.get(prefix);
  if (!off) return undefined;
  const out = new Map<string, number>();
  for (const sh of d.sheets) {
    if (!sh.doc) continue;
    const cp = prefix + sh.id + '/';
    for (const sp of sh.pins || []) {
      const at = sheetPinAt(sh, sp);
      const n = raw.netOfPoint.get(pkey(at[0] + off[0], at[1] + off[1]));
      if (n !== undefined) out.set(pkey(at[0], at[1]), currentIntoModule(cp, n, raw));
    }
  }
  return out;
}

/** Copies of the engine's whole frame (every node voltage and pin current, in engine order) at ~30 Hz since the last
 *  Restart / Clear, so the readouts can show any moment the scope's playhead is put on while paused. They are raw
 *  engine frames, mapped onto the sheet on screen when read (a copy of the view frame read wrongly once another sheet was
 *  opened), and they go when the circuit's topology changes (sendEdit): an old copy's arrays follow the old part list.
 *  When the budget is full every other copy goes (like the scope history), so a long run keeps its start at a coarser
 *  spacing. */
let snaps: Frame[] = [];
const SNAP_FLOATS = 8e6;
function copyFrame(f: LiveFrame): LiveFrame {
  return { ...f, nodeV: Float64Array.from(f.nodeV), pinI: f.pinI.map(a => (a ? Float64Array.from(a) : a)), wireI: Float64Array.from(f.wireI),
    extra: f.extra ? Object.fromEntries(Object.entries(f.extra).map(([k, v]) => [k, { ...v }])) : f.extra };
}
/** A copy of the engine's raw frame (one buffer for the pin currents, as in `raw`). */
function copyRaw(): Frame {
  const pinFlat = Float64Array.from(raw.pinFlat);
  const pinI = raw.pinI.map(a => { const o = (a as Float64Array).byteOffset / 8; return pinFlat.subarray(o, o + a.length); });
  return { t: raw.t, nodeV: Float64Array.from(raw.nodeV), pinI, netOfPoint: raw.netOfPoint,
    extra: raw.extra ? Object.fromEntries(Object.entries(raw.extra).map(([k, v]) => [k, { ...v }])) : raw.extra };
}
/** Every `snapStride`-th copy is kept (like the scope history's stride: halving alone thinned the start of a long run
 *  again at every halving, a 30-minute run kept 1 copy in its first 15); the newest one is always kept as the tail. */
let snapStride = 1, snapSkip = 0;
let snapTail: Frame | null = null;
function snapReset() { snaps = []; snapStride = 1; snapSkip = 0; snapTail = null; fineDrop(); }
interface SnapState { snaps: Frame[]; stride: number; skip: number; tail: Frame | null }
function snapSave(): SnapState { return { snaps, stride: snapStride, skip: snapSkip, tail: snapTail }; }
function snapRestore(s: SnapState) { snaps = s.snaps; snapStride = s.stride; snapSkip = s.skip; snapTail = s.tail; fineDrop(); }
function snapPush(f: Frame) {
  const last = snapTail ?? snaps[snaps.length - 1];
  if (last && f.t < last.t) snapReset();
  else if (last && f.t === last.t) { if (snapTail) snapTail = f; else snaps[snaps.length - 1] = f; return; }
  if (snapSkip > 0) { snapSkip--; snapTail = f; return; }
  snapSkip = snapStride - 1; snapTail = null;
  snaps.push(f);
  let size = f.nodeV.length;
  for (const a of f.pinI) size += a ? a.length : 0;
  const max = Math.max(64, Math.min(20000, Math.floor(SNAP_FLOATS / Math.max(1, size))));
  if (snaps.length > max) { snaps = snaps.filter((_, k) => k % 2 === 0); snapStride *= 2; snapSkip = snapStride - 1; }
}
/** The engine keeps whole frames far closer together than these copies (engine/live/snaps.ts): the paused playhead asks it
 *  for the moment under it, one request at a time (the newest position wins), and reads the nearer of its answer and the
 *  copy. `extra` (a block's own readouts) comes from the copy: the engine's frames hold voltages and currents. */
const fineFrame = signal<Frame | null>(null);
let fineBusy = false, fineWant: number | null = null, fineAsked: number | null = null, fineEpoch = 0;
function fineDrop() { fineEpoch++; fineBusy = false; fineAsked = null; if (fineFrame.peek()) fineFrame.value = null; }
function fineAsk() {
  if (fineBusy || fineWant === null || fineWant === fineAsked) return;
  fineBusy = true; fineAsked = fineWant;
  send({ t: 'snapAt', req: fineEpoch, time: fineWant });
}
function onSnap(m: SnapMsg) {
  if (m.req !== fineEpoch) return; // from before an edit or a restart
  fineBusy = false;
  if (m.nodeV && m.pinI && info && m.nodeV.length === raw.nodeV.length && m.pinI.length === raw.pinFlat.length) {
    const flat = m.pinI, off = info.pinOff, pinI: Float64Array[] = [];
    for (let k = 0; k + 1 < off.length; k++) pinI.push(flat.subarray(off[k], off[k + 1]));
    fineFrame.value = { t: m.time, nodeV: m.nodeV, pinI, netOfPoint: raw.netOfPoint, extra: snapAt(m.time)?.extra };
  }
  fineAsk();
}
/** Frames the engine stored since run time `from` (every k-th of them, at most about `max`), as the readouts see them: on the
 *  sheet being viewed. The Energy view averages over these instead of over the one frame per animation frame, which at
 *  a switching frequency that divides the frame rate shows the same few moments of the cycle again and again. Null: none
 *  yet (paused, just edited), or a request is still out. */
export function energyFrames(from: number, max = 256): Promise<Frame[] | null> {
  if (!info || !rawValid || snapsWait) return Promise.resolve(null);
  return new Promise(res => {
    const w = { epoch: fineEpoch, res: (f: Frame[] | null) => { clearTimeout(timer); res(f); } };
    // a core that never answers (it is restarting) must not block the next request
    const timer = setTimeout(() => { if (snapsWait === w) { snapsWait = null; res(null); } }, 800);
    snapsWait = w;
    send({ t: 'snapRange', req: fineEpoch, from, max });
  });
}
let snapsWait: { epoch: number; res: (f: Frame[] | null) => void } | null = null;
function onSnaps(m: SnapsMsg) {
  const w = snapsWait; snapsWait = null;
  if (!w) return;
  if (m.req !== w.epoch || !m.data || !info || m.nv !== raw.nodeV.length || m.rec !== 1 + m.nv + raw.pinFlat.length) { w.res(null); return; }
  const off = info.pinOff, out: Frame[] = [];
  let net0: Map<string, number> | null = null;
  for (let i = 0; i < m.n; i++) {
    const o = i * m.rec, pinI: Float64Array[] = [];
    const p0 = o + 1 + m.nv;
    for (let k = 0; k + 1 < off.length; k++) pinI.push(m.data.subarray(p0 + off[k], p0 + off[k + 1]));
    const rawF: Frame = { t: m.data[o], nodeV: m.data.subarray(o + 1, o + 1 + m.nv), pinI, netOfPoint: raw.netOfPoint };
    const vf = viewFrame(rawF) as Frame & { pinCur?: Map<string, number> };
    // one net map for the whole batch (a sheet view builds a new one per call, and the meter keys its plan on it)
    if (net0 && vf.netOfPoint !== raw.netOfPoint) vf.netOfPoint = net0; else net0 = vf.netOfPoint;
    const pc = sheetPinCurrents(rawF);
    if (pc) vf.pinCur = pc;
    out.push(vf);
  }
  w.res(out);
}
/** Most frames per real second the Energy view asks the engine to keep. */
const ENERGY_FPS = 40000;
let energyFrames_ = false;
/** The Energy view starts or stops asking for a stored frame per engine step. */
export function setEnergyFrames(on: boolean) {
  if (energyFrames_ === on) return;
  energyFrames_ = on;
  send({ t: 'energyOn', on });
  sendSampling();
}
/** Simulated seconds per wall second the engine really achieves (0 until measured). */
export const simRateNow = () => simRate;

/** The copy nearest to run time t. */
function snapAt(t: number): Frame | null {
  if (!snaps.length) return snapTail;
  let lo = 0, hi = snaps.length - 1;
  while (lo < hi) { const m = (lo + hi) >> 1; if (snaps[m].t < t) lo = m + 1; else hi = m; }
  const best = lo > 0 && Math.abs(snaps[lo - 1].t - t) < Math.abs(snaps[lo].t - t) ? snaps[lo - 1] : snaps[lo];
  return snapTail && Math.abs(snapTail.t - t) < Math.abs(best.t - t) ? snapTail : best;
}
/** A raw copy as the readouts see it: on the sheet being viewed, with its wire currents. The same copy on the same
 *  doc and sheet gives the same frame: readoutFrame re-runs on every new live frame, and a new object each time made
 *  every readout (Measurements, the inspector, the canvas's probe tags) re-render on each stepped frame while paused,
 *  however still the playhead stood (Step ran 5 to 10 times slower). */
let viewMemo: { s: Frame; d: BscDoc; path: unknown; topo: unknown; flat: unknown; f: LiveFrame } | null = null;
function snapView(s: Frame): LiveFrame {
  const d = doc.peek(), path = sheetPath.peek(), topo = topology.peek();
  const m = viewMemo;
  if (m && m.s === s && m.d === d && m.path === path && m.topo === topo && m.flat === flat) return m.f;
  const v = viewFrame(s);
  const pc = sheetPinCurrents(s);
  const f: LiveFrame = { ...v, wireI: wireCurrents(d, topo, v.pinI, undefined, pc), seq: -1, pinCur: pc };
  viewMemo = { s, d, path, topo, flat, f };
  return f;
}
/** A frame the readouts show instead of the live engine's: a finished transient run at the Analysis plot's playhead
 *  (panels/analysis/tranReadout.ts). It holds NaN for what the run did not save. Null: the live frame, or the scope's
 *  playhead while paused. */
export const readoutOverride = signal<Frame | null>(null);
let overMemo: { s: Frame; d: BscDoc; topo: unknown; f: LiveFrame } | null = null;
function overrideView(s: Frame): LiveFrame {
  const d = doc.peek(), topo = topology.peek();
  if (overMemo && overMemo.s === s && overMemo.d === d && overMemo.topo === topo) return overMemo.f;
  // (a wire's current needs every pin current: with one the run did not save, no wire claims a value)
  const whole = s.pinI.every(a => !a || Array.prototype.every.call(a, (c: number) => c === c));
  const f: LiveFrame = { ...s, wireI: whole ? wireCurrents(d, topo, s.pinI) : new Float64Array(d.wires.length).fill(NaN), seq: -1 };
  overMemo = { s, d, topo, f };
  return f;
}
/** What the readouts show: the transient run under the Analysis plot's playhead, else the moment under the scope's
 *  playhead while paused, else the live frame (at `readoutHz`). */
export const readoutFrame = computed<LiveFrame | null>(() => {
  const o = readoutOverride.value;
  if (o) { doc.value; return overrideView(o); }
  const t = scrubTime.value, f = frameRead.value;
  if (t !== null && !running.value) {
    // mapped onto the doc and sheet on screen: follow them
    sheetPath.value; doc.value;
    const s = snapAt(t), fine = fineFrame.value;
    if (fine && (!s || Math.abs(fine.t - t) <= Math.abs(s.t - t))) return snapView(fine);
    if (s) return snapView(s);
  }
  return f;
});
// a playhead put down (or moved) while paused asks the engine for that moment; running, there is nothing to ask for
effect(() => {
  const t = scrubTime.value;
  if (t === null || running.value) { fineWant = null; fineAsked = null; if (fineFrame.peek()) fineFrame.value = null; return; }
  fineWant = t;
  untracked(fineAsk);
});
let lastRead = 0;
/** seq of the frame last given to frameSlow / the snapshots, and to frameRead */
let slowSeq = -1, readSeq = -1;
/** Panels (measurements, inspector, sim time) at ~30 Hz and the readouts at readoutHz: smooth to the eye, still cheap
 *  because the measurements table is virtualized and only visible rows re-render. A frame that came too soon after the
 *  last refresh is taken by the animation loop once its turn comes (tick): the last frames before Pause or a halt
 *  usually came inside the gap, and no frame follows them (the readouts stayed up to 100 ms behind the scope). */
function slowPublish(lf: LiveFrame, force: boolean, now: number) {
  if (lf.seq !== slowSeq && (force || now - lastSlow > 33)) { lastSlow = now; slowSeq = lf.seq; frameSlow.value = lf; snapPush(copyRaw()); }
  if (lf.seq !== readSeq && (force || now - lastRead > 1000 / readoutHz.peek() - 8)) { lastRead = now; readSeq = lf.seq; frameRead.value = copyFrame(lf); }
}

function publishFrame(force = false) {
  if (!rawValid) return;
  const f = viewFrame(raw);
  const d = doc.peek();
  const pc = sheetPinCurrents(raw);
  wireBuf = wireCurrents(d, topology.peek(), f.pinI, wireBuf, pc);
  const lf: LiveFrame = { ...f, wireI: wireBuf, seq: ++seq, pinCur: pc };
  const now = performance.now();
  batch(() => {
    frame.value = lf;
    time.value = f.t;
    slowPublish(lf, force, now);
  });
}

/* ------------------------------------------------------------ worker protocol */
let reqId = 0;
const waiters = new Map<number, (m: any) => void>();
const reqKind = new Map<number, string>();
function send(m: ToCore, transfer: Transferable[] = []) { client.send(m, transfer); bandTap?.sent(m); }
/** The live tolerance band (state/band.ts) sees every command and every core message; it changes neither. */
let bandTap: { sent(m: ToCore): void; core(m: FromCore): void } | null = null;
export function setBandTap(t: typeof bandTap) { bandTap = t; }
/** The scope's sampler layout (row columns of each probe), for the band's corner rows. */
export function bandLayout() { return layout; }
function request<T = any>(m: ToCore & { id: number }, kind = m.t): Promise<T> {
  reqKind.set(m.id, kind);
  return new Promise<T>(res => { waiters.set(m.id, res); send(m); });
}
function settle(id: number | undefined, m: unknown) {
  if (id === undefined) return;
  reqKind.delete(id);
  const w = waiters.get(id);
  if (w) { waiters.delete(id); w(m); }
}
/** Resolves when every command sent so far has been answered (tests, scripts). */
export async function settled(): Promise<void> {
  flushEdit();
  for (let k = 0; k < 2000 && (waiters.size || queuedEdit || editInflight || topoInflight > 0); k++) await new Promise(r => setTimeout(r, 5));
}

/** doc version of the last load / edit sent; frames of older versions are dropped */
let docV = 0;
let sentV = 0;
let topoInflight = 0;

/* ------------------------------------------------------------ sampler layout (what the core samples per chunk) */
interface Layout { sv: number; probes: BscProbe[]; cols: { kind: string; a: number; b: number }[]; ptCol: Map<string, number> }
let svCounter = 0;
let layout: Layout = { sv: 0, probes: [], cols: [], ptCol: new Map() };
function buildSampler(d: BscDoc): SamplerSpec {
  const pts: number[] = [], partList: number[] = [], ro: { part: number; key: string }[] = [];
  const ptIdx = new Map<string, number>(), partIdx = new Map<number, number>();
  const pt = (at?: Pt) => { if (!at) return -1; const k = pkey(at[0], at[1]); let i = ptIdx.get(k); if (i === undefined) { i = ptIdx.size; ptIdx.set(k, i); pts.push(at[0], at[1]); } return i; };
  const pr = d.probes.map(p => {
    if (p.kind === 'v') return { kind: 'v', a: pt(p.at), b: -1 };
    if (p.kind === 'vd') return { kind: 'vd', a: pt(p.at), b: pt(p.ref) };
    // a current probe reads one pin of its part (`pin`, 0 by default): the entry is `part index | pin << 24`
    if (p.kind === 'i') { const i = d.parts.findIndex(q => q.id === p.part); if (i < 0) return { kind: 'x', a: -1, b: -1 }; const key = i + Math.min(255, probePin(p)) * 0x1000000; let j = partIdx.get(key); if (j === undefined) { j = partList.length; partIdx.set(key, j); partList.push(key); } return { kind: 'i', a: j, b: -1 }; }
    // a physical quantity: one of the part's readouts, sampled by the engine after the currents (SamplerSpec.ro)
    if (isQtyProbe(p)) { const i = d.parts.findIndex(q => q.id === p.part); if (i < 0) return { kind: 'x', a: -1, b: -1 }; let j = ro.findIndex(r => r.part === i && r.key === p.q); if (j < 0) { j = ro.length; ro.push({ part: i, key: p.q! }); } return { kind: 'q', a: j, b: -1 }; }
    return { kind: 'x', a: -1, b: -1 };
  });
  for (const at of digitalPoints(d)) pt(at);
  // the logic analyzer's nets, thresholded by the engine on every step (in digital.ts's order of net channels)
  const logic = logicNetSpecs(d).map(s => ({ pt: pt(s.at), thr: s.thr }));
  const nP = ptIdx.size;
  // row columns: 0 = t, 1.. = point voltages, 1 + nP.. = part currents, then the readouts of the quantity probes
  const cols = pr.map(c => c.kind === 'i' ? { ...c, a: 1 + nP + c.a } : c.kind === 'q' ? { ...c, a: 1 + nP + partList.length + c.a } : { ...c, a: c.a >= 0 ? 1 + c.a : -1, b: c.b >= 0 ? 1 + c.b : -1 });
  const ptCol = new Map<string, number>();
  for (const [k, i] of ptIdx) ptCol.set(k, 1 + i);
  layout = { sv: ++svCounter, probes: d.probes, cols, ptCol };
  return { sv: layout.sv, pts, parts: partList, logic, ...(ro.length ? { ro } : {}) };
}
const colOf = (at: Pt) => layout.ptCol.get(pkey(at[0], at[1])) ?? -1;

let rowBuf = new Float64Array(0);
function ingestRows(m: FrameMsg) {
  if (m.sv !== layout.sv || !m.nRows) return;
  const rows = m.rows, st = m.stride;
  const tr = traces.peek(), rec = tr.record;
  const traceOk = tr.probes === layout.probes;
  if (rowBuf.length !== layout.cols.length) rowBuf = new Float64Array(layout.cols.length);
  const iv = sampleIv();
  const cols = layout.cols;
  for (let r = 0; r < m.nRows; r++) {
    const off = r * st, t = rows[off];
    digitalRow(rows, off);
    if (!traceOk) continue;
    // (a tolerance: the core's peak-detect rows come exactly one interval apart and must not be dropped by round-off)
    if (t < nextSample - iv * 1e-3 && !(m.force && r === m.nRows - 1)) continue;
    // peak-detect pairs sit at their bin's first and last step, closer than one interval to the next bin's first
    nextSample = t + iv * 0.2;
    for (let j = 0; j < cols.length; j++) {
      const c = cols[j];
      rowBuf[j] = c.kind === 'v' || c.kind === 'i' || c.kind === 'q' ? (c.a >= 0 ? rows[off + c.a] : NaN) : c.kind === 'vd' ? (c.a >= 0 && c.b >= 0 ? rows[off + c.a] - rows[off + c.b] : NaN) : NaN;
    }
    rec.push(t, rowBuf);
    // paused: rows still on their way (or from Step) are drawn at the next tick
    if (!running.peek()) pausedRows = true;
  }
}

/* ------------------------------------------------------------ messages from the core */
let pending: FrameMsg | null = null;
let recycle: ArrayBuffer[] = [];
let usAvg = 0;
/** timestep the engine reported on its last load / edit (the readout shows the timebase cap instead while it applies) */
let infoDt = dt.peek();
function ack() { const b = recycle; recycle = []; send({ t: 'ack', bufs: b }, b); }

function onCore(m: FromCore) {
  bandTap?.core(m);
  switch (m.t) {
    case 'frame': onFrame(m); return;
    case 'snap': onSnap(m); return;
    case 'snaps': onSnaps(m); return;
    case 'prefer': settle(m.id, m); return;
    case 'loaded': {
      const wasEdit = reqKind.get(m.id) === 'edit', wasResume = reqKind.get(m.id) === 'resume';
      topoInflight--;
      if (wasEdit) editDone(m.ms);
      if (m.info.v === sentV) {
        applyInfo(m.info);
        batch(() => {
          engineName.value = m.info.engine;
          engineNative.value = !!m.info.native;
          // an empty sheet is not a broken circuit: no "no ground" error, no JS-engine fallback warning
          engineDiags.value = emptyDoc() ? [] : m.engineDiags.map(tagGmin);
          loadDiags.value = emptyDoc() ? [] : m.diags;
          scriptDiagsToConsole(m.diags);
          runDiags.value = [];
          halted.value = !m.info.runnable && !emptyDoc();
          dt.value = infoDt = m.info.dt;
        });
        // a tab that came back: its diagnostics and run state as it left them
        const st = resumeStash;
        if (m.resumed && st) batch(() => { [loadDiags.value, engineDiags.value, runDiags.value] = st.diags; halted.value = st.halted || !m.info.runnable; });
        // an edit that needed a reload starts over like a load (a tab whose engine was no longer kept, too)
        if (wasEdit || (wasResume && !m.resumed)) resetTraces();
        digitalReset(curChannels, engineDoc, !!m.resumed, colOf);
        // (only the reply of the current resume: a late one for a tab already left again dropped the next tab's stash)
        if (wasResume) resumeStash = null;
      }
      settle(m.id, m);
      return;
    }
    case 'edited': {
      topoInflight--;
      editDone(m.ms);
      if (m.info.v === sentV) {
        applyInfo(m.info);
        // an edit may fix earlier runtime errors: keep only runtime warnings
        scriptDiagsToConsole(m.stepDiags);
        batch(() => {
          // nothing may stay about a part that is gone: the load-time list too (it was only replaced on a full load)
          const live = (x: Diag) => !gminStale(x) && !partsGone(x) && !namesGonePart(x);
          runDiags.value = addDiags(runDiags.peek().filter(x => x.severity === 'warning' && live(x)), m.stepDiags.map(tagGmin));
          loadDiags.value = emptyDoc() ? [] : m.diags;
          engineDiags.value = emptyDoc() ? [] : engineDiags.peek().filter(live);
          scriptDiagsToConsole(m.diags);
          halted.value = !m.info.runnable && !emptyDoc();
          dt.value = infoDt = m.info.dt;
        });
        digitalReset(curChannels, engineDoc, true, colOf);
      }
      settle(m.id, m);
      return;
    }
    case 'params': case 'press': settle(m.id, m); return;
    // the MCU debugger: a command's answer, or a program that stopped (the live view paused there)
    case 'debug': if (m.halt) running.value = false; onDebugMsg(m); settle(m.id, m); return;
  }
}

function onFrame(m: FrameMsg) {
  // frames of a document version that was replaced (or whose load reply is still on its way): drop, but ack
  if (m.v !== sentV || !info || info.v !== m.v || topoInflight > 0) {
    recycle.push(m.nodeV.buffer as ArrayBuffer, m.pinI.buffer as ArrayBuffer);
    ack();
    if (m.reply !== undefined && reqKind.get(m.reply) === 'step') settle(m.reply, m);
    return;
  }
  const t0 = performance.now();
  if (running.peek() && m.steps) { mdSteps += m.steps; mdAdv += m.simAdv; trackSimRate(m.time); } else { rateWall = 0; mdSteps = 0; mdAdv = 0; }
  // (before the rows: with the engine's own net edges the rows are not thresholded again)
  digitalNetEdges(m.ldig, m.sv === layout.sv);
  ingestRows(m);
  if (m.dig) digitalEdges(m.dig);
  if (m.logs.length) logsToConsole(m.logs);
  stepsTotal += m.steps; engineWallTotal += m.wallMs;
  if (m.steps) usAvg = usAvg ? usAvg * 0.8 + 0.2 * (m.wallMs * 1000 / m.steps) : m.wallMs * 1000 / m.steps;
  batch(() => {
    handleReport(m.diags, m.halted);
    stepsPerFrame.value = m.steps;
    if (m.steps) usPerStep.value = usAvg;
    if (lagging.peek() !== m.lag && running.peek()) lagging.value = m.lag;
    if (iterations.peek() !== m.iters) iterations.value = m.iters;
    const sdt = m.maxDt > 0 ? m.maxDt : infoDt;
    if (dt.peek() !== sdt) dt.value = sdt;
    if (m.baseDt > 0 && dtBase.peek() !== m.baseDt) dtBase.value = m.baseDt;
    const ls = liveSimplified.peek();
    if (ls.above !== m.simplifyAbove || ls.list.map(x => x.id).join() !== m.simplified.map(x => x.id).join()) liveSimplified.value = { list: m.simplified, above: m.simplifyAbove };
  });
  if (pending) recycle.push(pending.nodeV.buffer as ArrayBuffer, pending.pinI.buffer as ArrayBuffer);
  pending = m;
  procMs += performance.now() - t0;
  if (m.force) { publishPending(); if (m.reply !== undefined) settle(m.reply, m); }
}

/** Copy the pending frame into the persistent mirror arrays and publish it; give the buffers back to the core. */
function publishPending() {
  const m = pending;
  if (!m) return;
  pending = null;
  if (raw.nodeV.length !== m.nodeV.length) raw = { ...raw, nodeV: new Float64Array(m.nodeV.length) };
  (raw.nodeV as Float64Array).set(m.nodeV);
  if (raw.pinFlat.length === m.pinI.length) raw.pinFlat.set(m.pinI);
  raw.t = m.time;
  raw.extra = m.extra ?? undefined;
  rawValid = true;
  recycle.push(m.nodeV.buffer as ArrayBuffer, m.pinI.buffer as ArrayBuffer);
  publishFrame(m.force);
  ack();
}

/** The engine worker died: the replies to the commands in flight will never come (their waits end with no result). */
function dropInflight() {
  topoInflight = 0; editInflight = false; queuedEdit = null;
  for (const [id, w] of [...waiters]) { waiters.delete(id); w({ ok: false, error: 'the engine worker stopped', bad: null, runnable: false, diag: null }); }
  reqKind.clear();
}
const client = new LiveClient(onCore, () => { engineThread.value = 'inline'; dropInflight(); startEngine(); },
  !((typeof location !== 'undefined' && /[?&]worker=0/.test(location.search)) || (globalThis as { __bsNoWorker?: boolean }).__bsNoWorker));
engineThread.value = client.mode;

/* ------------------------------------------------------------ load / edit */
/** 'wasm' when the WASM module loaded in the core; each document load tries it first and falls back to JS per document. */
let preferred: 'js' | 'wasm' | null = null;

function loadEngine(r: BscDoc): Promise<void> {
  // a restart (a load, Reset) begins without the start-up kick: the circuit is watched again from t = 0
  liveKick = null;
  const d = engineInput(r);
  const v = ++docV; sentV = v;
  topoInflight++;
  resetTraces();
  // a restart is not an edit of the running state: its halts are reported, never retried (handleReport)
  lastEditT = null;
  // a load restarts at t = 0; the previous document's frame must not be drawn on the new one meanwhile
  raw.t = 0; rawValid = false;
  batch(() => { time.value = 0; frame.value = null; frameSlow.value = null; frameRead.value = null; });
  const sampler = buildSampler(d);
  debugReset();
  const done = request({ t: 'load', id: ++reqId, v, doc: d, sampler }).then(() => {});
  sendRun();
  return done;
}

/** The live view's start-up kick (state/liveKick.ts): while set, the document the engine runs gets the kick's current
 *  pulse added (never the user's document, nor engineDoc: the pulse source and its ground are the last parts, after every
 *  part the readouts index). Set or cleared with an engine edit, the state kept. */
let liveKick: ((d: BscDoc) => BscDoc) | null = null;
export function setLiveKick(add: ((d: BscDoc) => BscDoc) | null) {
  if (!add && !liveKick) return;
  liveKick = add;
  editEngine(root.peek());
}
/** The document the live engine runs (flattened, without the kick). */
export const liveDoc = (): BscDoc => engineDoc;

/** Edits wait while one is in flight in the core; only the latest waiting document is sent (big documents: a drag
 *  sends one edit per engine round trip instead of queueing one per mouse move). */
let editInflight = false;
let queuedEdit: BscDoc | null = null;
let slowTimer: ReturnType<typeof setTimeout> | null = null;
/** True while an engine edit has taken longer than 120 ms (the frame is cleared so stale currents are never drawn). */
export const editPending = signal(false);
function editEngine(r: BscDoc) {
  if (editInflight) { queuedEdit = r; return; }
  sendEdit(r);
}
function sendEdit(r: BscDoc) {
  lastEditT = raw.t;
  // the readouts' copies follow the old part and net list: a paused playhead now reads the frames after the edit
  snapReset();
  const d0 = engineInput(r), d = liveKick ? liveKick(d0) : d0;
  const v = ++docV; sentV = v;
  topoInflight++;
  editInflight = true;
  syncProbes(engineDoc);
  const sampler = buildSampler(d);
  if (!slowTimer) slowTimer = setTimeout(() => { slowTimer = null; if (editInflight && !editPending.peek()) batch(() => { editPending.value = true; frame.value = null; }); }, 120);
  void request({ t: 'edit', id: ++reqId, v, doc: d, sampler }, 'edit');
  sendRun();
}
function editDone(_ms: number) {
  editInflight = false;
  if (queuedEdit) { const q = queuedEdit; queuedEdit = null; sendEdit(root.peek() === q ? q : root.peek()); return; }
  if (slowTimer) { clearTimeout(slowTimer); slowTimer = null; }
  if (editPending.peek()) editPending.value = false;
}
/** Send a waiting engine edit now (call before anything that needs the engine in step with the document). */
export function flushEdit() {
  if (!queuedEdit) return;
  const q = queuedEdit; queuedEdit = null;
  sendEdit(root.peek() === q ? q : root.peek());
}

/** Switch engines (e.g. 'wasm' when the pkg is present). Reloads the document; resolves once it is loaded. */
export async function useEngine(prefer?: 'js' | 'wasm') {
  if (prefer === 'js') { preferred = 'js'; await request({ t: 'prefer', id: ++reqId, engine: 'js' }); await loadEngine(root.peek()); return; }
  // the UI thread keeps its own copy of the module for capabilities, model fitting and netlist export
  loadWasmModule().catch(() => { /* reported by the core's own load */ });
  const r = await request<{ ok: boolean; error?: string }>({ t: 'prefer', id: ++reqId, engine: 'wasm' });
  if (!r.ok) {
    preferred = 'js';
    engineDiags.value = [{ severity: 'warning', code: 'E_ENGINE', message: `WASM engine failed to load: ${r.error}. Using the JS live engine.`, fix: 'Rebuild ui/src/engine/wasm/pkg with scripts/build-wasm.ps1.', parts: [], at: [], time: null, source: 'editor' }];
    return;
  }
  preferred = 'wasm';
  sendNativeConfig();
  await loadEngine(root.peek());
}

/** The tolerance band runs its corner engines in WASM and compares them with the nominal one, so while the band is on
 *  the nominal live engine stays on WASM too (a heavy board that runs natively is reloaded on WASM, from t = 0). */
let nativeHeld = false;
export function holdNativeForBand(hold: boolean) {
  if (nativeHeld === hold) return;
  nativeHeld = hold;
  if (preferred !== 'wasm') return;
  sendNativeConfig();
  if (hold && engineNative.peek()) void loadEngine(root.peek());
}

/** Desktop app, live worker: heavy circuits run on the native live engine (engine/live/native.ts, core.ts useNative).
 *  `localStorage['bs.liveNative']` = 'on' (every circuit) or 'off' (never) overrides 'auto', for checks. */
function sendNativeConfig() {
  const ok = isDesktop() && client.mode === 'worker' && typeof navigator !== 'undefined';
  let mode: 'auto' | 'on' | 'off' = 'auto';
  try { const v = localStorage.getItem('bs.liveNative'); if (v === 'on' || v === 'off') mode = v; } catch { /* no storage */ }
  if (nativeHeld) mode = 'off';
  let slice = true;
  let loop = true, par = false;
  try { slice = localStorage.getItem('bs.liveNativeSlice') !== 'off'; loop = localStorage.getItem('bs.liveNativeLoop') !== 'off'; par = localStorage.getItem('bs.liveNativePar') === 'on'; } catch { /* no storage */ }
  client.send({ t: 'native', base: ok ? (browserLiveBase() ?? nativeBase(navigator.userAgent, location.protocol)) : null, mode, slice, loop, par });
}

/* ------------------------------------------------------------ traces */
/** Clear the scope history (the Clear button): traces restart from now, probes and windows stay. */
export function clearTraces() { resetTraces(); }
function resetTraces() {
  const d = engineDoc;
  snapReset();
  traces.value = { probes: d.probes, record: new TraceRecord(d.probes.length), window: traces.peek().window, version: traces.peek().version + 1 };
  nextSample = 0;
}
function syncProbes(d: BscDoc) {
  const t = traces.peek();
  if (t.probes === d.probes) return;
  const old = new Map(t.probes.map((p, i) => [p.label, i]));
  t.record.remap(d.probes.map(p => old.get(p.label) ?? -1));
  traces.value = { probes: d.probes, record: t.record, window: t.window, version: t.version + 1 };
}

/** Value of a probe in a frame (NaN when it cannot be resolved). */
export function probeValue(p: BscProbe, f: Frame, d: BscDoc = engineDoc): number { return probeValueOf(p, f, d); }

/* ------------------------------------------------------------ controls */
export function play() { running.value = true; }
export function pause() { running.value = false; }
export function toggle() { running.value = !running.peek(); }
/** An empty sheet has nothing to simulate: its clock stays at 0 until the first part is placed. */
const emptyDoc = () => !engineDoc.parts.length;
/** The circuit has nothing on it to run (no part, no module): Run, Step, Simulate and the analyses are off until a part
 *  is placed (the toolbar, the menus, the keys, the palette and the agent tools say why). */
export const circuitEmpty = computed(() => { const r = root.value; return !r.parts.length && !(r.sheets?.length); });
/** What a run on an empty circuit answers. */
export const EMPTY_RUN = 'The schematic is empty. Place a part first, then run it.';
function sendRun() { send({ t: 'run', on: running.peek() && !emptyDoc() }); }
running.subscribe(() => sendRun());
/** Advance n timesteps while paused; resolves when the stepped frame is published. */
export function step(n = 50): Promise<void> {
  running.value = false;
  flushEdit();
  if (!runnable && !topoInflight) return Promise.resolve();
  return request({ t: 'step', id: ++reqId, n }).then(() => { bumpTraces(); digitalTick(); });
}
/** A command for the MCU debugger of a part (engine/mcuDebugCore.ts); `part` is the engine's id (enginePartId). */
export function debugCmd(part: string, cmd: DbgCmd): Promise<DbgMsg> {
  flushEdit();
  return request<DbgMsg>({ t: 'debug', id: ++reqId, part, cmd });
}
/** The engine's id of a part of the sheet shown (a part in a module sheet has the sheet path in front). */
export function enginePartId(part: string): string { return flat ? pathPrefix(sheetPath.peek()) + part : part; }
/** Restart from t = 0 with the current document. */
export function reset() { void loadEngine(root.peek()); }
export function setSpeed(s: number) {
  // 1 ps/s ... 10 s/s; the live core shrinks the engine's max step to follow (engine/live/core.ts applyDt)
  speed.value = Math.max(1e-12, Math.min(10, s));
  simRate = 0; ivSent = 0; liveRate.value = 0; liveMeanDt.value = 0; mdSteps = 0; mdAdv = 0;
  const t = traces.peek();
  traces.value = { ...t, window: speed.peek() * 6, version: t.version + 1 };
  send({ t: 'speed', speed: speed.peek(), quality: liveQuality.peek() });
  sendSampling();
}
/** Live quality: Exact (the circuit as drawn, at the speed it can run), Balanced or Fast (keep the timebase with reduced
 *  accuracy). The toolbar and the banner over the canvas say what each one changes. */
export function setLiveQuality(q: LiveQuality) {
  liveQuality.value = q;
  simRate = 0; liveRate.value = 0; liveMeanDt.value = 0; mdSteps = 0; mdAdv = 0;
  send({ t: 'speed', speed: speed.peek(), quality: q });
}
export function setWindow(w: number) { const t = traces.peek(); traces.value = { ...t, window: w, version: t.version + 1 }; sendSampling(); }
/** Rows, and the playhead's frame copies: those stay a screenful per shown width (each is a copy of the whole circuit). */
function sendSampling() {
  const f = scopeFocus.peek(), w = traces.peek().window;
  const cover = f.length ? Math.min(w, f[f.length - 1][1] - f[0][0]) : w;
  let snapDt = Math.max(sampleIv(), cover / SNAP_PER_VIEW, sampleIv() * ROWS_MAX / SNAPS_MAX);
  // the Energy view wants a frame for every engine step (switching edges and ringing last a few steps): at most ENERGY_FPS
  // of them per real second, kept in the core's own short memory
  if (energyFrames_) snapDt = Math.max(infoDt, Math.min(snapDt, Math.max(speed.peek(), simRate) / ENERGY_FPS));
  send({ t: 'sampleDt', dt: sampleIv(), snapDt });
}
const SNAP_PER_VIEW = 8192;
/** Most copies per real second: each is a return from the engine, so a zoomed view must not ask for one per step. */
const SNAPS_MAX = 2000;
function sampleIv() { return Math.min(speed.peek(), simRate > 0 ? simRate * 1.2 : Infinity) / ROWS_MAX; }
/** Simulated seconds per wall second really achieved: a circuit that cannot keep up with the timebase would otherwise
 *  get its rows at the requested rate's spacing (1 000 a second, 1.7 us apart, on a buck stepping at 10 ns). */
let simRate = 0, rateWall = 0, rateT = 0, ivSent = 0, mdSteps = 0, mdAdv = 0;
scopeFocus.subscribe(() => sendSampling());
function trackSimRate(t: number) {
  const now = performance.now();
  if (!rateWall || t < rateT) { rateWall = now; rateT = t; return; }
  if (now - rateWall < 500) return;
  simRate = (t - rateT) / ((now - rateWall) / 1000);
  rateWall = now; rateT = t;
  liveRate.value = simRate;
  if (mdSteps > 0 && mdAdv > 0) liveMeanDt.value = mdAdv / mdSteps;
  mdSteps = 0; mdAdv = 0;
  const iv = sampleIv();
  if (iv > 0 && Math.abs(iv / (ivSent || iv * 2) - 1) > 0.25) { ivSent = iv; sendSampling(); }
}
/** Add a probe to the document (one undo step) and to the scope. */
export function addProbe(p: BscProbe, author: Author = 'user') { applyOps({ op: 'probe', probe: p }, author); }
/** True while a live drag's value is being applied (ParamSlider, scrubbed labels): the engine ramps to it (rampParam). */
let dragRamp = false;
/** A dragged value is reached linearly over the run time since the drag's previous one, as a turned pot, instead of
 *  jumping at one engine time (one jump per screen frame was a staircase on the scope). The first value of a drag
 *  ramps over one 60 Hz frame of run time; values further apart than RAMP_MAX_S of wall time start afresh, and no ramp
 *  is longer. Wall seconds, times the timebase. */
/** The wall time (ms) the page sent the previous value of the drag in progress, 0 when none (state/dragRamp.ts). */
let lastDragSent = 0;
/** Apply a value of a slider being dragged while running: `apply` runs applyOps; the engine then reaches the value
 *  linearly over the run time since the drag's previous value instead of jumping (a typed value still jumps). */
export function applyDragged<T>(apply: () => T): T {
  dragRamp = true;
  try { return apply(); } finally { dragRamp = false; }
}
/** Live parameter edit: goes through applyOps (undo + activity) and reaches the engine via setParam, no restart. */
export function setParam(id: string, key: string, value: unknown, author: Author = 'user') {
  applyOps({ op: 'set', id, key, value }, author, { merge: `${author}|${id}.${key}` });
}
/** Canvas reports its frame rate here. */
export function reportFps(v: number) { fps.value = v; }

/** Sim time of the last live edit; an engine that cannot continue from the edited state restarts once (see below). */
let lastEditT: number | null = null;
function handleReport(nd: Diag[], halt?: boolean) {
  scriptDiagsToConsole(nd);
  // The engine sometimes cannot continue from the state carried over by Live::edit (e.g. a ctrl block's outputs
  // restart while a converter is switching) and fails with E_TIMESTEP / E_NEWTON right after the edit. Rather than
  // leaving the user halted, restart once from t = 0 with the edited circuit and say so.
  if (halt && lastEditT !== null && raw.t >= lastEditT && raw.t - lastEditT < 2e-3 && nd.some(d => d.code === 'E_TIMESTEP' || d.code === 'E_NEWTON')) {
    const at = raw.t;
    lastEditT = null;
    void loadEngine(root.peek()).then(() => {
      // not a problem with the circuit: say what happened once, plainly, and keep the details in the console
      showToast('Simulation restarted from t = 0 to apply your change.');
      pushConsole('', `Restarted from t = 0 after an edit: the engine could not continue from the previous state (${nd[0].code} at t = ${(at * 1e3).toFixed(3)} ms). ${nd[0].message}`, 'warn', at);
    });
    return;
  }
  if (nd.length) runDiags.value = addDiags(runDiags.peek(), nd.map(tagGmin)).slice(-50);
  if (halt && !halted.peek()) halted.value = true;
  if (halt) runnable = false;
}
function bumpTraces() {
  const t = traces.peek();
  traces.value = { ...t, version: t.version + 1 };
}

/* ------------------------------------------------------------ console (ctrl print / log, script errors) */
/** Most lines pushed per frame; a chatty controller (log every step) would otherwise flood the Console panel. */
const CONSOLE_MAX_PER_DRAIN = 200;
function logsToConsole(logs: { t: number; part: string; text: string }[]) {
  if (logs.length > CONSOLE_MAX_PER_DRAIN) {
    const dropped = logs.length - CONSOLE_MAX_PER_DRAIN;
    pushConsole(String(logs[0].part), `… ${dropped} earlier console lines in this frame were dropped (more than ${CONSOLE_MAX_PER_DRAIN} per frame)`, 'warn', logs[0].t);
    logs = logs.slice(-CONSOLE_MAX_PER_DRAIN);
  }
  for (const l of logs) pushConsole(String(l.part), String(l.text), 'log', typeof l.t === 'number' ? l.t : undefined);
}
/** Console lines arrive with every engine frame; kept for callers of the old API. */
export function drainConsole() { /* the live engine core sends ctrl log() / print lines with each frame */ }
/** Script errors (E_SCRIPT: ctrl compile / runtime errors) also go to the Console panel as errors. */
function scriptDiagsToConsole(ds: Diag[]) {
  for (const d of ds) if (d.code === 'E_SCRIPT') pushConsole(d.parts[0] || 'ctrl', d.message, d.severity === 'warning' ? 'warn' : 'error', d.time ?? undefined);
}

/* ------------------------------------------------------------ document tabs (QL-04) */
/** The live state of documents in other tabs: the engine waits parked in the core, its traces, history, logic
 *  recordings, run state and diagnostics here; back on the tab it all continues where it stopped. */
interface TabLive { root: BscDoc; traces: Traces; digital: DigitalState; nextSample: number; running: boolean; speed: number; t: number; diags: [Diag[], Diag[], Diag[]]; halted: boolean; snaps: SnapState }
const tabLive = new Map<number, TabLive>();
let liveTab = activeDoc.peek();
/** The root document the engine runs (the tab being left still has it when the next one loads). */
let liveRoot: BscDoc = root.peek();
let resumeStash: TabLive | null = null;
function parkTab(key: number, r: BscDoc) {
  flushEdit();
  if (!engineDoc.parts.length) return;
  tabLive.delete(key);
  tabLive.set(key, { root: r, traces: traces.peek(), digital: digital.peek(), nextSample, running: running.peek(), speed: speed.peek(), t: raw.t,
    diags: [loadDiags.peek(), engineDiags.peek(), runDiags.peek()], halted: halted.peek(), snaps: snapSave() });
  send({ t: 'park', key });
  // as many as the core keeps engines for: the traces and history (MBs per tab) of a tab whose engine the core let go
  // were kept for nothing, as were those of a background tab closed since
  for (const k of [...tabLive.keys()]) if (!docs.peek().some(t => t.id === k)) { tabLive.delete(k); send({ t: 'drop', key: k }); }
  for (const k of tabLive.keys()) { if (tabLive.size <= PARK_MAX) break; tabLive.delete(k); send({ t: 'drop', key: k }); }
}
function resumeEngine(r: BscDoc, key: number, st: TabLive) {
  const d = engineInput(r);
  const v = ++docV; sentV = v;
  topoInflight++;
  lastEditT = null;
  setSpeed(st.speed);
  nextSample = st.nextSample;
  // the same probes (a document with sheets gets a new flat copy of them)
  traces.value = { ...st.traces, probes: d.probes, version: traces.peek().version + 1 };
  digital.value = st.digital;
  resumeStash = st;
  raw.t = st.t; rawValid = false;
  // its diagnostics and run state at once, not on the reply: a tab left again before the reply was parked with the
  // previous tab's (a blown fuse's warning then showed in a circuit without a fuse)
  // the readouts' copies too: back on a paused tab, its playhead moves them again
  snapRestore(st.snaps); frameRead.value = null;
  batch(() => { time.value = st.t; frame.value = null; frameSlow.value = null; running.value = st.running; [loadDiags.value, engineDiags.value, runDiags.value] = st.diags; halted.value = st.halted; });
  void request({ t: 'resume', id: ++reqId, v, key, doc: d, sampler: buildSampler(d) }, 'resume');
  sendRun();
}

/* ------------------------------------------------------------ failed parts (state/liveFault.ts) */
let faultsSent = liveFaults.peek();
effect(() => {
  const f = liveFaults.value;
  if (f === faultsSent) return;
  faultsSent = f;
  untracked(() => editEngine(root.peek()));
});

/* ------------------------------------------------------------ document follow */
onChange(e => {
  const d = e.root, prevRoot = liveRoot;
  liveRoot = d;
  if (e.kind === 'load') {
    queuedEdit = null;
    // failed parts belong to the circuit they were failed in
    if (Object.keys(liveFaults.peek()).length) { faultsSent = {}; liveFaults.value = faultsSent; }
    // a tool picked in the previous document (placing a part, wiring) does not follow to this one
    if (tool.peek().kind !== 'select') setTool('select');
    const tab = activeDoc.peek();
    if (tab !== liveTab) { parkTab(liveTab, prevRoot); liveTab = tab; }
    for (const k of [...tabLive.keys()]) if (!docs.peek().some(t => t.id === k)) { tabLive.delete(k); send({ t: 'drop', key: k }); }
    const st = tabLive.get(tab);
    tabLive.delete(tab);
    if (st && st.root === d) { resumeEngine(d, tab, st); return; }
    if (st) send({ t: 'drop', key: tab });
    batch(() => { if (d.sim.speed) setSpeed(d.sim.speed); });
    // a newly opened circuit runs, whatever the previous one was doing; the previous one's diagnostics are not its own
    batch(() => { running.value = true; loadDiags.value = []; engineDiags.value = []; runDiags.value = []; halted.value = false; });
    void loadEngine(d);
    return;
  }
  if (e.kind === 'topology') { editEngine(d); return; }
  // the circuit temperature (sim.temp): every part that depends on it changes, so the engine takes the whole circuit again
  if (prevRoot && prevRoot.sim?.temp !== d.sim?.temp) { editEngine(d); return; }
  if (e.kind === 'params') {
    const prefix = flat ? pathPrefix(e.path) : '';
    if (flat) engineInput(d); // keep the flat copy (ids, probes) in step with the root
    // non-numeric values (ctrl code, model names, kinds, colours) need the engine to rebuild the part: edit with the
    // whole document (state kept where nets and parts survive), so new code runs at once and its E_SCRIPT errors surface
    if (!e.ops.length || e.ops.some(op => op.op === 'set' && ((typeof op.value !== 'number' && typeof op.value !== 'boolean') || op.id in liveFaults.peek()))) { editEngine(d); return; }
    flushEdit();
    const ops = e.ops.flatMap(op => (op.op === 'set' ? [{ id: prefix + op.id, key: op.key, value: op.value }] : []));
    // a fuse replaced / a breaker reset (editor/fuseState.ts): its blow warning (and the tag on the part) ends; a new blow warns again
    const mended = new Set(e.ops.flatMap(o => (o.op === 'set' && (o.key === 'replaced' || (o.key === 'blown' && !o.value)) ? [prefix + o.id] : [])));
    if (mended.size && runDiags.peek().some(x => x.code === 'W_FUSE_BLOWN')) runDiags.value = runDiags.peek().filter(x => !(x.code === 'W_FUSE_BLOWN' && x.parts.some(p => mended.has(p))));
    // replace previous E_PARAM diags for these parts
    const ids = new Set(e.ops.map(o => (o.op === 'set' ? o.id : '')));
    const rampSpans = () => { const now = performance.now(); const r = dragRampSpans(speed.peek(), now, lastDragSent); lastDragSent = now; return r; };
    void request<{ bad: Diag | null; runnable: boolean }>({ t: 'params', id: ++reqId, ops, ...(dragRamp && running.peek() ? { ramp: rampSpans() } : {}) }).then(r => {
      runnable = r.runnable;
      loadDiags.value = [...loadDiags.peek().filter(x => !(x.code === 'E_PARAM' && x.parts.some(p => ids.has(p)))), ...(r.bad ? [r.bad] : [])];
      halted.value = !r.runnable || loadDiags.peek().some(x => x.severity === 'error');
    });
    return;
  }
  // meta: probes, sim settings, sheet navigation (view changed: remap the frame)
  if (flat || hasSheets(d)) engineInput(d); else engineDoc = withFaults(d);
  syncProbes(engineDoc);
  if (layout.probes !== engineDoc.probes || e.ops.some(o => o.op === 'probe' || o.op === 'del')) {
    send({ t: 'sampler', sampler: buildSampler(engineDoc) });
    if (e.ops.some(o => o.op === 'probe' || o.op === 'del')) digitalReset(curChannels, engineDoc, true, colOf);
  }
  if (!e.ops.length) publishFrame(true);
  if (e.doc.sim !== e.prev.sim && e.doc.sim.speed && e.doc.sim.speed !== e.prev.sim.speed) setSpeed(e.doc.sim.speed);
});

/* ------------------------------------------------------------ loop (UI thread: publish, never simulate) */
/** Wall time on the UI thread per animation frame for the simulation (frame copy, wire currents, traces), smoothed. */
export const tickMs = signal(0);
let tickAvg = 0, tickPub = 0, procMs = 0, pausedRows = false;
let lastPub = 0;
function tick(now: number) {
  const tStart = performance.now();
  // the Analysis view fills the window and the schematic is not shown: about 4 frames a second, not 60, while the
  // engine keeps running and the scope keeps every sample (QL-26)
  const hidden = viewMode.peek() === 'analysis', every = hidden ? 250 : 0;
  if (pending && now - lastPub >= every) { lastPub = now; publishPending(); }
  // a frame the panels or readouts skipped (too soon after their last refresh): theirs once the gap has passed
  const lf = frame.peek();
  if (lf && rawValid && (lf.seq !== slowSeq || lf.seq !== readSeq)) { const t = performance.now(); batch(() => slowPublish(lf, false, t)); }
  if ((running.peek() || pausedRows) && now - lastTraceSig > Math.max(33, every)) { lastTraceSig = now; pausedRows = false; bumpTraces(); digitalTick(); }
  tickAvg = tickAvg * 0.9 + 0.1 * (performance.now() - tStart + procMs);
  procMs = 0;
  if (now - tickPub > 500) { tickPub = now; tickMs.value = +tickAvg.toFixed(2); }
  requestAnimationFrame(tick);
}

// start: engine preference first (the core loads the WASM module), then the document
function startEngine() {
  sendRun();
  send({ t: 'speed', speed: speed.peek(), quality: liveQuality.peek() });
  sendSampling();
  const js = typeof location !== 'undefined' && /[?&]engine=js/.test(location.search);
  if (wasmAvailable() && !js && preferred !== 'js') useEngine('wasm').catch(e => {
    engineDiags.value = [{ severity: 'warning', code: 'E_ENGINE', message: `WASM engine failed: ${e instanceof Error ? e.message : e}`, fix: 'Using the JS live engine.', parts: [], at: [], time: null, source: 'editor' }];
  });
  else void loadEngine(root.peek());
}
startEngine();
if (typeof requestAnimationFrame === 'function') requestAnimationFrame(tick);

/* ------------------------------------------------------------ readouts */
/** The engine's own net of every grid point of the document it runs (liveDoc()), for the frame just published: the
 *  frame's netOfPoint is the sheet on screen's, and for a moment after a load it is still the old circuit's. */
export const liveNetOfPoint = (): Map<string, number> => raw.netOfPoint;
/** Voltage at a grid point (NaN if not on a net). */
export function pointV(at: Pt, f: Frame | null = frame.peek()): number {
  if (!f) return NaN;
  const n = f.netOfPoint.get(pkey(at[0], at[1]));
  return n === undefined ? NaN : f.nodeV[n];
}
/** V, I, P for a part: two-pin = across pins 1-2 and current into pin 1; regulators = output side. */
export function partReading(id: string, f: Frame | null = frame.peek()): { v: number; i: number; p: number; pinV: number[]; pinI: number[] } | null {
  if (!f) return null;
  const d = doc.peek();
  const k = d.parts.findIndex(p => p.id === id);
  return k < 0 ? null : readingAt(d.parts[k], k, f);
}
/** partReading of the part at index `k` of the document (no search: `readings` walks every part, and a search per part
 *  made it quadratic, 2.2 s per readout at 30,000 parts, HX4-16). */
function readingAt(part: BscPart, k: number, f: Frame): { v: number; i: number; p: number; pinV: number[]; pinI: number[] } | null {
  // a bypassed part is not simulated: no reading at all, never the voltage across its pins with 0 A (editor/bypass.ts)
  if (bypassOf(part)) return null;
  const pinV = part.pins.map(q => pointV(q, f));
  const pinI = Array.from(f.pinI[k] || part.pins.map(() => 0));
  let v: number, i: number, p: number;
  if (part.type === 'reg') { v = pinV[1] - pinV[pinV.length > 3 ? 3 : 2]; i = -pinI[1]; p = pinI.reduce((s, c, j) => s + c * pinV[j], 0); }
  else if (part.pins.length === 1) { v = pinV[0]; i = pinI[0]; p = 0; }
  else if (part.pins.length === 2) { v = pinV[0] - pinV[1]; i = pinI[0]; p = v * i; }
  else { v = pinV[0] - pinV[pinV.length - 1]; i = pinI[0]; p = pinI.reduce((s, c, j) => s + c * (pinV[j] || 0), 0); }
  return { v, i, p, pinV, pinI };
}

/** V / I / P per part id, refreshed with frameSlow (measurements table, inspector). */
export const readings = computed<Record<string, { v: number; i: number; p: number }>>(() => {
  const f = readoutFrame.value;
  const out: Record<string, { v: number; i: number; p: number }> = {};
  if (!f) return out;
  const parts = doc.value.parts;
  for (let k = 0; k < parts.length; k++) {
    const part = parts[k];
    if (part.type === 'gnd') continue;
    const r = readingAt(part, k, f);
    if (r) out[part.id] = { v: r.v, i: r.i, p: r.p };
  }
  return out;
});
/** Display floor of the live readouts: 1e-9 of the circuit's largest |V| and |I| in the frame (their product for
 *  power). Below it a value is solver residue (pV and fA on an idle resistor of a 5 V circuit) and reads 0; a real
 *  small signal of the circuit's own scale stays. Exports (CSV, copy) keep the exact values. */
export const readoutFloor = computed(() => {
  const f = readoutFrame.value;
  let v = 0, i = 0;
  if (f) {
    for (let k = 0; k < f.nodeV.length; k++) { const x = Math.abs(f.nodeV[k]); if (x > v && isFinite(x)) v = x; }
    for (const pi of f.pinI) if (pi) for (let k = 0; k < pi.length; k++) { const x = Math.abs(pi[k]); if (x > i && isFinite(x)) i = x; }
  }
  return { V: v * 1e-9, A: i * 1e-9, W: v * i * 1e-9 };
});
/** A live readout as shown: 0 below the display floor of its unit (V, A, W), else the value. */
export function floored(x: number, unit: string): number {
  const fl = (readoutFloor.value as Record<string, number>)[unit];
  return fl !== undefined && Math.abs(x) < fl ? 0 : x;
}
/** Number of nets (nodes) in the circuit. */
export const nodeCount = computed(() => topology.value.nNets);

/** Unit of a probe ('V' for v / vd, 'A' for i, the readout's unit for a quantity probe: engine/probe.ts probeUnit). */
export const probeUnit = (p: BscProbe) => probeUnitOf(p, engineDoc);

/** Transient parameter change straight to the engine, not recorded in the document (momentary push buttons). */
export function pressParam(id: string, key: string, value: unknown) {
  void request<{ diag: Diag | null }>({ t: 'press', id: ++reqId, part: id, key, value }).then(r => {
    if (r.diag) runDiags.value = [...runDiags.peek(), r.diag].slice(-50);
  });
}

/** Console input: text for a part that takes it (a USB-UART bridge sends it on TXD to the MCU). Echoed to the Console. */
export function sendConsoleText(part: string, text: string) {
  pushConsole(part, '→ ' + text, 'log');
  void request<{ diag: Diag | null }>({ t: 'text', id: ++reqId, part, text }).then(r => {
    if (r.diag) { pushConsole(part, r.diag.message, 'error'); runDiags.value = [...runDiags.peek(), r.diag].slice(-50); }
  });
}

/** Add a net to the logic analyzer (probe with logic: true), thresholded at `thr` volts (family threshold). */
export function addLogicProbe(at: Pt, label: string, thr = 1.65, author: Author = 'user') {
  applyOps({ op: 'probe', probe: { label, kind: 'v', at, logic: true, thr } as any }, author);
}
export { digital } from '../logic/digital';
