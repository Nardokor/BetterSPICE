// The Faust tab's state (panels/faust/FaustPanel.tsx): the program the Export Faust dialog handed over with Listen,
// the test signal and levels, the program's sliders, what plays, the Render and Save WAV buttons, and the live input
// (proposals/faust-web/PROPOSAL.md, phases 1-4).
//
// Play exports the circuit as it is now with the dialog's options (a dk program at the audio device's rate: it holds
// matrices per rate and runs the nearest one, which would detune the circuit), compiles it in the Faust worker,
// checks it offline for one second on the input it is about to get (render.ts safetyCheck), and only then connects
// it to the speakers through faust/player.ts.
//
// The schematic stays in the loop while the tab follows the circuit tab Listen came from. A pot or slider resistor
// moved in the circuit moves the program's slider (faust/links.ts), and the tab's sliders write the part, so the live
// simulation follows. Any other change of the circuit, or Listen again with other options, exports and compiles the
// program again, checks it, and swaps the node with a short crossfade; a circuit that no longer exports, or a program
// the check refuses, leaves the last program playing with a note.
//
// The `circuit` signal plays the circuit's own input sources (bs-wasm faustDrive, run in an analysis worker): the
// input the export chooses its Newton iterations on. Render runs the program offline on it and draws the result
// against the export's model run in Rust and the transient analysis (faust/drive.ts). Save WAV renders the program
// offline on the tab's input and saves every output as a 32-bit float WAV file.
//
// The `live` signal is a microphone or an audio interface (faust/live.ts), without the browser's voice processing.
// The input stays open only while the program plays (the browser shows that it records); choosing it while nothing
// plays asks for the permission and names the inputs, then closes it. A live program plays on an AudioContext made
// for low latency, the others on one made for steady playback: Play makes the context again when the kind changes
// (and switching to the live input while a program plays starts it again). The offline check runs on white noise at
// the input's full scale.
import { effect, signal } from '@preact/signals';
import type { BscDoc } from '@/engine/types';
import type { FaustInterface, FaustOptions } from '@/engine/wasm';
import type { FaustCompiled, FaustControl } from '@/faust/compile';
import type { FaustGraph, LiveChannel, Peaks } from '@/faust/player';
import { audioInputs, closeLiveInput, liveErrorText, liveProcessing, liveUnavailable, openLiveInput, type LiveInput } from '@/faust/live';
import { fileSamples, monoMix, signalSamples, type SignalSpec } from '@/faust/signals';
import { circuitKey, LinkSync, makeLinks, type FaustLink } from '@/faust/links';
import { driveInputs, renderFigures, sameInput, type FaustDrive, type RenderFigures } from '@/faust/drive';
import { flatten, hasSheets, withAuxLabels } from '@/editor/flatten';
import * as C from '@/state/circuit';

/** What the dialog hands over, and the program as last exported. */
export interface FaustSession {
  /** The dialog's options (no sample rate: Play sets the device's for dk). */
  opts: FaustOptions;
  /** The method of the program (`auto` resolved). */
  method: 'sos' | 'dk' | 'wdf';
  text: string;
  /** The file name the export offers, without `.dsp`: the program compiles under it. */
  base: string;
  /** The names of the program's inputs and outputs, in order. */
  inputNames: string[];
  outputNames: string[];
  /** The circuit as exported (sheets flattened). */
  doc: BscDoc;
  /** The circuit tab (state/circuit.ts activeDoc) the program follows. */
  tab: number;
}

export type FaustPhase = 'idle' | 'loading' | 'compiling' | 'checking' | 'playing' | 'error';

export interface FaustSettings {
  signal: SignalSpec;
  /** Which inputs get the signal. */
  inputsOn: boolean[];
  left: number;
  right: number;
  /** Monitor level, dB of full scale per volt. */
  monitorDb: number;
  /** The audio input of the `live` signal (empty: the system's default) and the channel it gives. */
  liveDevice: string;
  liveChannel: LiveChannel;
}

export const faustSession = signal<FaustSession | null>(null);
export const faustPhase = signal<FaustPhase>('idle');
/** The error of the last Play, or a note on what plays. */
export const faustMessage = signal('');
export const faustSettings = signal<FaustSettings>({ signal: { kind: 'sine', freq: 1000, volts: 0.1 }, inputsOn: [true], left: 0, right: 0, monitorDb: -20, liveDevice: '', liveChannel: 'mix' });
/** The program's controls, from the last compile (null before the first). */
export const faustControls = signal<FaustControl[] | null>(null);
/** Slider values by label (the part id): the circuit's while the tab follows it, else the tab's own. */
export const faustValues = signal<Record<string, number>>({});
export const faustMeter = signal<Peaks | null>(null);
/** The program as it plays: compiled at the device's rate. */
export const faustPlaying = signal<{ compiled: FaustCompiled; sr: number; reexported: boolean } | null>(null);
/** A changed circuit or new options are being exported, compiled and checked while the last program plays. */
export const faustUpdating = signal(false);
/** The audio file of the `file` signal, mixed to one channel at the device's rate. */
export const faustFile = signal<{ name: string; buffer: AudioBuffer } | null>(null);
/** The circuit's own sources the `circuit` signal plays, as last sampled: per input, whether it holds still (then a
 *  1 kHz sine of 1 V plays), and the length of the loop. */
export const faustDriveInfo = signal<{ inputs: string[]; sine: boolean[]; seconds: number } | null>(null);
/** The live input as last opened: its name and channels, the latency from input to output in seconds (0 until a
 *  program plays on it), the voice processing the browser kept on, and the audio inputs to choose from. */
export const faustLive = signal<{ label: string; channels: number; latency: number; processing: string[]; devices: { id: string; label: string }[] } | null>(null);

/** The last Render: the program offline on the circuit's own sources, the export's model run in Rust on them, and the
 *  transient analysis (`tran` empty and `noTran` saying why when there is none), per output. */
export interface FaustRenderResult {
  sr: number;
  method: string;
  inputs: string[];
  outputs: string[];
  sine: boolean[];
  program: Float32Array[];
  model: number[][];
  tran: number[][];
  lag: number;
  from: number;
  figures: RenderFigures;
  noTran: string | null;
  ms: number;
}
export const faustRender = signal<FaustRenderResult | null>(null);
/** Render or Save WAV in progress. */
export const faustBusy = signal<'' | 'render' | 'wav'>('');

/** Length of a Save WAV of a test signal or of the circuit's sources (looped); a file is saved whole, up to WAV_MAX_SECONDS. */
export const WAV_SECONDS = 5;
export const WAV_MAX_SECONDS = 300;

let audio: AudioContext | null = null;
let graph: FaustGraph | null = null;
let seq = 0;
let raf = 0;
const cache = new Map<string, FaustCompiled>();
let links: FaustLink[] = [];
let sync: LinkSync | null = null;
/** circuitKey of the circuit the playing program came from. */
let playedKey = '';
let watch: (() => void) | null = null;
let debounce: ReturnType<typeof setTimeout> | null = null;
let updating: Promise<void> | null = null;
let again = false;
/** faustMessage holds a note of an update that failed (the last program keeps playing). */
let updateNote = false;
/** The drive the `circuit` signal plays, and the key of the circuit, options and rate it was sampled for. */
let drive: FaustDrive | null = null;
let driveKey = '';
/** The open live input, and a counter that drops an open that a newer one replaced. */
let liveIn: LiveInput | null = null;
let liveSeq = 0;
/** The latency category the AudioContext was made with. */
let audioHint: AudioContextLatencyCategory = 'playback';

/** How long the circuit must stay unchanged before a new program is exported. */
const SETTLE_MS = 400;

/** The circuit the export reads: sheets flattened, like the SPICE netlist export. */
export function faustExportDoc(): { doc: BscDoc; missing: string[] } {
  const r = C.root.peek();
  const fl = hasSheets(r) ? flatten(r) : null;
  return { doc: fl ? fl.doc : withAuxLabels(r), missing: fl?.missing ?? [] };
}

const num = (v: unknown, d: number) => (typeof v === 'number' && Number.isFinite(v) ? v : typeof v === 'string' && Number.isFinite(parseFloat(v)) ? parseFloat(v) : d);

/** The level and frequency of the circuit's own first input source (a vsin's `amp` and `freq`), for the defaults. */
function sourceDefaults(s: FaustSession): { volts: number; freq: number } {
  const part = (s.doc.parts ?? []).find((p: { id?: string }) => p.id === s.inputNames[0]) as { p?: Record<string, unknown> } | undefined;
  const p = part?.p ?? {};
  return { volts: Math.max(0.001, num(p.amp, 0.1)), freq: Math.max(1, num(p.freq, 1000)) };
}

const following = (s: FaustSession | null) => !!s && C.activeDoc.peek() === s.tab;

/** Takes a program from the Export Faust dialog and shows the Faust tab of the dock. While a program of the same
 *  circuit plays, the new one replaces it in place; otherwise what plays stops. */
export async function listenTo(s: Omit<FaustSession, 'tab'>) {
  const next: FaustSession = { ...s, tab: C.activeDoc.peek() };
  const prev = faustSession.peek();
  if (graph && prev && prev.tab === next.tab) {
    faustSession.value = { ...next, text: prev.text };
    fitSettings(next);
    void refresh(true);
  } else {
    await stopFaust();
    const d = sourceDefaults(next);
    const set = faustSettings.peek();
    faustSession.value = next;
    faustSettings.value = {
      signal: { ...set.signal, volts: d.volts, freq: d.freq, ...(set.signal.kind === 'file' && !faustFile.peek() ? { kind: 'sine' as const } : {}) },
      inputsOn: next.inputNames.map(() => true),
      left: 0, right: Math.min(1, next.outputNames.length - 1), monitorDb: set.monitorDb,
      liveDevice: set.liveDevice, liveChannel: set.liveChannel,
    };
    drive = null; driveKey = '';
    faustDriveInfo.value = null;
    faustRender.value = null;
    faustControls.value = null;
    faustValues.value = {};
    faustPhase.value = 'idle';
    faustMessage.value = '';
    updateNote = false;
  }
  startWatch();
  const { dockExtra } = await import('@/panels/dock-state');
  dockExtra.value = 'faust';
}

/** The routing and input switches fitted to a program whose inputs or outputs changed. */
function fitSettings(s: FaustSession) {
  const set = faustSettings.peek(), last = s.outputNames.length - 1;
  faustSettings.value = {
    ...set,
    inputsOn: s.inputNames.map((_, i) => set.inputsOn[i] ?? true),
    left: Math.min(set.left, last), right: Math.min(set.right, last),
  };
}

/** `frames` frames of the tab's input for a program of `n` inputs (one second by default: the safety render). */
function inputSamples(set: FaustSettings, n: number, sr: number, frames = Math.round(sr)): Float32Array[] {
  if (set.signal.kind === 'circuit') {
    return Array.from({ length: n }, (_, i) => (set.inputsOn[i] && drive?.u[i] ? fileSamples(drive.u[i], frames) : new Float32Array(frames)));
  }
  const f = faustFile.peek(), k = set.signal.kind;
  // a live input is not known in advance: the check runs on white noise at its full scale
  const one = k === 'file' ? fileSamples(f ? f.buffer.getChannelData(0) : new Float32Array(0), frames) : signalSamples(k === 'live' ? 'noise' : k, sr, frames, set.signal.freq);
  for (let i = 0; i < one.length; i++) one[i] *= set.signal.volts;
  return Array.from({ length: n }, (_, i) => (set.inputsOn[i] ? one : new Float32Array(frames)));
}

interface Exported { text: string; method: FaustSession['method']; iface: FaustInterface; doc: BscDoc }

/** The program of `doc` with the session's options, at `sr` for dk. */
async function exportAt(s: FaustSession, doc: BscDoc, sr: number): Promise<Exported> {
  const W = await import('@/engine/wasm');
  const iface = await W.faustInterface(doc);
  let prog = await W.exportFaustProgram(doc, s.method === 'dk' ? { ...s.opts, sr: [sr] } : s.opts);
  // auto may now resolve to dk: export again at the device's rate
  if (prog.method === 'dk' && s.method !== 'dk') prog = await W.exportFaustProgram(doc, { ...s.opts, sr: [sr] });
  return { text: prog.text, method: prog.method, iface, doc };
}

/** The session after an export: the program, its method and, where the options take the defaults, its ports. */
function sessionAfter(s: FaustSession, ex: Exported): FaustSession {
  const def = (ps: { name: string; default: boolean }[]) => ps.filter(p => p.default).map(p => p.name);
  return {
    ...s, text: ex.text, method: ex.method, doc: ex.doc,
    inputNames: s.opts.source?.length ? s.opts.source : def(ex.iface.inputs),
    outputNames: s.opts.outputs?.length ? s.opts.outputs : def(ex.iface.outputs),
  };
}

async function compileCached(text: string, base: string, onStage?: (st: 'loading' | 'compiling') => void): Promise<FaustCompiled> {
  const hit = cache.get(text);
  if (hit) return hit;
  const F = await import('@/faust/client');
  const c = await F.compileFaust(text, base, { onStage });
  cache.clear(); // one program kept: a compiled module is a few hundred kB
  cache.set(text, c);
  return c;
}

interface Linked { links: FaustLink[]; sync: LinkSync; values: Record<string, number>; key: string }

/** The links of a compiled program, and the values the circuit gives them now (made, not yet in use). */
function linksOf(compiled: FaustCompiled, ex: Exported): Linked {
  const sliders = compiled.summary.controls.filter(c => c.kind === 'hslider' || c.kind === 'vslider' || c.kind === 'nentry');
  const ls = makeLinks(ex.iface.controls, sliders);
  const sy = new LinkSync(ls, (path, v, part) => {
    graph?.setParam(path, v);
    faustValues.value = { ...faustValues.peek(), [part]: v };
  });
  // the circuit's values, noted as sent: they go with the node's start values
  const values: Record<string, number> = { ...faustValues.peek() };
  for (const l of ls) {
    const p = (ex.doc.parts as unknown as { id: string; p?: Record<string, unknown> }[]).find(x => x.id === l.part);
    const v = num(p?.p?.[l.key], NaN);
    if (Number.isFinite(v)) { values[l.part] = v; sy.note(l.part, v); }
  }
  return { links: ls, sync: sy, values, key: circuitKey(ex.doc, ls) };
}

function useLinks(k: Linked) {
  links = k.links; sync = k.sync; playedKey = k.key;
  faustValues.value = k.values;
}

/** Values to apply to a new program: its sliders at `values` by label, else at their defaults. */
function valuesFor(cs: FaustControl[], values: Record<string, number>): Record<string, number> {
  const out: Record<string, number> = {};
  for (const c of cs) if (c.kind === 'hslider' || c.kind === 'vslider' || c.kind === 'nentry') out[c.path] = Math.min(c.max, Math.max(c.min, values[c.label] ?? c.init));
  return out;
}

/** The options of the session's program at `sr`. */
const optsAt = (s: FaustSession, sr: number): FaustOptions => (s.method === 'dk' ? { ...s.opts, sr: [sr] } : s.opts);

/** The circuit's drive of the session's program for `doc` at `sr` (bs-wasm faustDrive in an analysis worker). With
 *  the transient analysis it can take a second. */
async function fetchDrive(s: FaustSession, doc: BscDoc, sr: number, withTran: boolean): Promise<FaustDrive> {
  const { runCall } = await import('@/panels/analysis/pool');
  return runCall<FaustDrive>('faustDrive', [JSON.stringify(doc), JSON.stringify(optsAt(s, sr)), sr, withTran]);
}

/** The drive the `circuit` signal plays for `doc` at `sr`: sampled again only when the circuit, the options or the
 *  rate changed. */
async function circuitDrive(s: FaustSession, doc: BscDoc, sr: number): Promise<FaustDrive> {
  const key = JSON.stringify([doc, optsAt(s, sr), sr]);
  if (drive && driveKey === key) return drive;
  const d = await fetchDrive(s, doc, sr, false);
  drive = d; driveKey = key;
  faustDriveInfo.value = { inputs: d.inputs, sine: d.sine, seconds: (d.u[0]?.length ?? 0) / d.sr };
  return d;
}

/** The drive as the player's buffer: one channel per input. */
function driveBuffer(ctx: BaseAudioContext, d: FaustDrive): AudioBuffer {
  const n = Math.max(1, d.u[0]?.length ?? 1);
  const b = ctx.createBuffer(Math.max(1, d.u.length), n, d.sr);
  driveInputs(d).forEach((ch, i) => b.copyToChannel(ch, i));
  return b;
}

const errText = (e: unknown) => String((e as { message?: string })?.message ?? e);

/** The page's AudioContext, made in a click so the browser lets it play. `hint`: made again for this latency category
 *  when it was made for another and nothing plays on it. */
function ensureAudio(hint?: AudioContextLatencyCategory): AudioContext {
  if (audio && hint && hint !== audioHint && !graph) { const a = audio; audio = null; void a.close(); }
  if (!audio) { audioHint = hint ?? audioHint; audio = new AudioContext({ latencyHint: audioHint }); }
  return audio;
}

const hintFor = (set: FaustSettings): AudioContextLatencyCategory => (set.signal.kind === 'live' ? 'interactive' : 'playback');

/** The sources of the tab's signal on a graph, then the signal itself. */
function feed(g: FaustGraph, set: FaustSettings) {
  if (drive) g.setDrive(driveBuffer(g.ctx, drive));
  // the second channel of a one-channel input would be silence
  g.setLive(liveIn?.stream ?? null, liveIn && liveIn.channels < 2 ? 'mix' : set.liveChannel);
  g.setSignal(set.signal, faustFile.peek()?.buffer ?? null);
}

/** Opens the live input the settings name at `sr`, unless it is open; shows it, and the inputs to choose from. */
async function openLive(sr: number): Promise<LiveInput> {
  const why = liveUnavailable();
  if (why) throw Object.assign(new Error(why), { name: 'Unavailable' });
  const want = faustSettings.peek().liveDevice;
  if (liveIn && (!want || liveIn.deviceId === want)) return liveIn;
  const my = ++liveSeq;
  const l = await openLiveInput(want, sr);
  if (my !== liveSeq) { closeLiveInput(l); throw Object.assign(new Error('replaced'), { name: 'Replaced' }); }
  closeLiveInput(liveIn);
  liveIn = l;
  const devices = await audioInputs().catch(() => []);
  faustLive.value = { label: l.label, channels: l.channels, latency: 0, processing: liveProcessing(l), devices };
  return l;
}

/** Releases the live input (the browser's recording indicator goes off); the tab keeps showing its name. */
function closeLive() {
  liveSeq++;
  closeLiveInput(liveIn);
  liveIn = null;
}

const liveMessage = (e: unknown) => ((e as { name?: string })?.name === 'Unavailable' ? errText(e) : liveErrorText(e));

/** The latency from the live input to the output, as the browser reports it. The meters call it again: the output's
 *  share is 0 for a moment after the context starts. */
function showLatency(ctx: AudioContext) {
  const l = faustLive.peek();
  if (!l || !liveIn) return;
  const c = ctx as AudioContext & { outputLatency?: number };
  const latency = (c.baseLatency || 0) + (c.outputLatency || 0) + liveIn.latency;
  if (Math.abs(latency - l.latency) > 5e-4) faustLive.value = { ...l, latency };
}

export async function playFaust() {
  const s0 = faustSession.value;
  if (!s0 || faustPhase.value === 'playing') return;
  const my = ++seq;
  const live = () => my === seq;
  const ctx = ensureAudio(hintFor(faustSettings.peek()));
  void ctx.resume();
  const sr = ctx.sampleRate;
  try {
    faustMessage.value = '';
    updateNote = false;
    faustPhase.value = 'compiling';
    if (faustSettings.peek().signal.kind === 'live') {
      try { await openLive(sr); }
      catch (e) { if (live()) { faustPhase.value = 'error'; faustMessage.value = liveMessage(e); } return; }
      if (!live()) return;
    }
    const ex = await exportAt(s0, following(s0) ? faustExportDoc().doc : s0.doc, sr);
    if (!live()) return;
    const s = sessionAfter(s0, ex);
    faustSession.value = s;
    fitSettings(s);
    const compiled = await compileCached(ex.text, s.base, st => { if (live()) faustPhase.value = st; });
    if (!live()) return;
    const linked = linksOf(compiled, ex);
    useLinks(linked);
    faustControls.value = compiled.summary.controls;
    const controls = valuesFor(compiled.summary.controls, linked.values);
    const set = faustSettings.peek();
    faustPhase.value = 'checking';
    if (set.signal.kind === 'circuit') { await circuitDrive(s, ex.doc, sr); if (!live()) return; }
    const F = await import('@/faust/client');
    const chk = await F.checkFaust(compiled, sr, inputSamples(set, compiled.summary.inputs, sr), controls, s.outputNames);
    if (!live()) return;
    if (!chk.ok) { faustPhase.value = 'error'; faustMessage.value = chk.reason; return; }
    const { FaustGraph } = await import('@/faust/player');
    const g = await FaustGraph.create(ctx, compiled, s.base);
    if (!live()) { g.dispose(); return; }
    g.setInputs(set.inputsOn);
    g.setOutputs(set.left, set.right);
    g.setMonitor(set.monitorDb);
    for (const [p, v] of Object.entries(controls)) g.setParam(p, v);
    try { feed(g, faustSettings.peek()); }
    catch (e) { g.dispose(); faustPhase.value = 'error'; faustMessage.value = liveMessage(e); closeLive(); return; }
    g.start();
    graph = g;
    showLatency(ctx);
    faustPlaying.value = { compiled, sr, reexported: s.method === 'dk' };
    faustPhase.value = 'playing';
    meterLoop();
  } catch (e) {
    if (!live()) return;
    const fe = e as { message?: string; line?: number | null; cancelled?: boolean };
    if (fe.cancelled) { faustPhase.value = 'idle'; return; }
    faustPhase.value = 'error';
    faustMessage.value = fe.line ? `Faust compile error at line ${fe.line}: ${fe.message}` : String(fe.message ?? e);
  }
}

/** Exports, compiles and checks the program again while the last one plays, and swaps it in. `force`: even if the
 *  circuit did not change (new options). One at a time: a change during an update runs one more after it. */
function refresh(force = false): Promise<void> {
  if (updating) { again = true; return updating; }
  updating = (async () => {
    try { await update(force); }
    finally { updating = null; faustUpdating.value = false; }
    if (again) { again = false; await refresh(true); }
  })();
  return updating;
}

async function update(force: boolean) {
  const s0 = faustSession.peek(), g0 = graph;
  if (!s0 || !g0 || !following(s0)) return;
  const my = seq;
  const live = () => my === seq && graph === g0;
  const doc = faustExportDoc().doc;
  // back to the circuit that plays (an Undo after a change that failed): its note is over
  if (!force && circuitKey(doc, links) === playedKey) { clearNote(); return; }
  faustUpdating.value = true;
  const keep = 'The last program keeps playing.';
  const fail = (m: string) => { if (live()) { faustMessage.value = `${m} ${keep}`; updateNote = true; } };
  let ex: Exported;
  try { ex = await exportAt(s0, doc, g0.ctx.sampleRate); }
  catch (e) { fail(`The circuit no longer exports: ${(e as Error).message}`); return; }
  if (!live()) return;
  const s = sessionAfter(s0, ex);
  // the same program (a change that does not reach it, or Listen with the same options): nothing to swap
  if (ex.text === s0.text) { playedKey = circuitKey(ex.doc, links); faustSession.value = s; clearNote(); return; }
  let compiled: FaustCompiled;
  try { compiled = await compileCached(ex.text, s.base); }
  catch (e) {
    const fe = e as { message?: string; line?: number | null };
    fail(`${fe.line ? `Faust compile error at line ${fe.line}: ` : ''}${fe.message}`);
    return;
  }
  if (!live()) return;
  const linked = linksOf(compiled, ex);
  const controls = valuesFor(compiled.summary.controls, linked.values);
  const set0 = faustSettings.peek(), sr = g0.ctx.sampleRate;
  const set = { ...set0, inputsOn: s.inputNames.map((_, i) => set0.inputsOn[i] ?? true) };
  const before = drive;
  if (set.signal.kind === 'circuit') {
    try { await circuitDrive(s, ex.doc, sr); }
    catch (e) { fail(`The circuit's sources could not be sampled: ${errText(e)}`); return; }
    if (!live()) return;
  }
  const F = await import('@/faust/client');
  const chk = await F.checkFaust(compiled, sr, inputSamples(set, compiled.summary.inputs, sr), controls, s.outputNames);
  if (!live()) return;
  // refused: the last program plays on, and this circuit is not tried again until it changes
  if (!chk.ok) { playedKey = linked.key; fail(chk.reason); return; }
  useLinks(linked);
  faustSession.value = s;
  fitSettings(s);
  const fitted = faustSettings.peek();
  const newDrive = fitted.signal.kind === 'circuit' && drive && !sameInput(before, drive) ? drive : null;
  if (g0.fits(compiled)) {
    await g0.swap(compiled, s.base, controls);
    if (!live()) return;
    g0.setInputs(fitted.inputsOn);
    g0.setOutputs(fitted.left, fitted.right);
    // the circuit's sources changed with it: the loop starts again with the new ones
    if (newDrive) { g0.setDrive(driveBuffer(g0.ctx, newDrive)); g0.setSignal(fitted.signal); }
  } else {
    // other inputs or outputs: a new graph, after the old one fades out
    const { FaustGraph } = await import('@/faust/player');
    const g = await FaustGraph.create(g0.ctx, compiled, s.base);
    if (!live()) { g.dispose(); return; }
    graph = g;
    await g0.stop();
    g0.dispose();
    g.setInputs(fitted.inputsOn);
    g.setOutputs(fitted.left, fitted.right);
    g.setMonitor(fitted.monitorDb);
    for (const [p, v] of Object.entries(controls)) g.setParam(p, v);
    feed(g, fitted);
    g.start();
  }
  faustControls.value = compiled.summary.controls;
  faustPlaying.value = { compiled, sr, reexported: s.method === 'dk' };
  clearNote();
}

function clearNote() {
  if (updateNote) { faustMessage.value = ''; updateNote = false; }
}

/** Follows the circuit: linked values at once, the rest once it settles. */
function startWatch() {
  if (watch) return;
  watch = effect(() => {
    const r = C.root.value;
    const tab = C.activeDoc.value;
    const s = faustSession.peek();
    if (!s || tab !== s.tab) return;
    sync?.sync(r);
    if (debounce) clearTimeout(debounce);
    debounce = setTimeout(() => {
      debounce = null;
      const s1 = faustSession.peek();
      if (!following(s1)) return;
      // parts inside sheets reach the links through the flattened circuit
      if (hasSheets(C.root.peek())) sync?.sync(faustExportDoc().doc);
      if (graph) void refresh();
    }, SETTLE_MS);
  });
}

function stopWatch() {
  watch?.();
  watch = null;
  if (debounce) { clearTimeout(debounce); debounce = null; }
}

function meterLoop() {
  cancelAnimationFrame(raf);
  let last = 0;
  const tick = (t: number) => {
    if (!graph) return;
    if (t - last > 80) {
      last = t;
      const p = graph.peaks();
      faustMeter.value = p;
      if (liveIn) showLatency(graph.ctx as AudioContext);
      if (p.nonFinite) {
        graph.mute();
        faustPhase.value = 'error';
        faustMessage.value = 'The program gave a value that is not a number while it played, so its output is muted. Lower the input level and press Play again.';
        void stopFaust(false);
        return;
      }
    }
    raf = requestAnimationFrame(tick);
  };
  raf = requestAnimationFrame(tick);
}

/** Stops what plays (with a short fade) or what is being prepared, and releases the live input. `idle`: back to the
 *  idle state (not after an error, whose message stays). `keepLive`: the live input stays open (Play follows). */
export async function stopFaust(idle = true, keepLive = false) {
  const my = ++seq;
  cancelAnimationFrame(raf);
  const g = graph;
  graph = null;
  faustPlaying.value = null;
  faustMeter.value = null;
  faustUpdating.value = false;
  clearNote(); // "the last program keeps playing" is over
  if (idle && faustPhase.value !== 'error') faustPhase.value = 'idle';
  if (g) { await g.stop(); g.dispose(); }
  if (!keepLive && my === seq) closeLive();
  // the device sleeps until the next Play (unless one started meanwhile)
  if (audio && my === seq) void audio.suspend();
}

/** Changes settings; what plays follows at once. A higher input level is not checked again offline: the meters
 *  mute a program that then gives a value that is not a number. */
export function setFaustSettings(patch: Partial<FaustSettings>) {
  const prev = faustSettings.value;
  const next = { ...prev, ...patch };
  faustSettings.value = next;
  const g = graph;
  if (patch.signal && next.signal.kind === 'circuit' && prev.signal.kind !== 'circuit') { void startCircuit(g); return; }
  const isLive = next.signal.kind === 'live', wasLive = prev.signal.kind === 'live';
  if (isLive && (!wasLive || (patch.liveDevice !== undefined && patch.liveDevice !== prev.liveDevice))) { void startLive(g, !wasLive); return; }
  if (!g) return;
  if (patch.signal) {
    if (next.signal.kind !== prev.signal.kind || next.signal.freq !== prev.signal.freq) g.setSignal(next.signal, faustFile.peek()?.buffer ?? null);
    else if (next.signal.volts !== prev.signal.volts) g.setVolts(next.signal.volts);
  }
  if (wasLive && !isLive) closeLive();
  if (isLive && patch.liveChannel !== undefined && patch.liveChannel !== prev.liveChannel) feed(g, next);
  if (patch.inputsOn) g.setInputs(next.inputsOn);
  if (patch.left !== undefined || patch.right !== undefined) g.setOutputs(next.left, next.right);
  if (patch.monitorDb !== undefined) g.setMonitor(next.monitorDb);
}

/** The `live` signal chosen, or another input: opens it. While a program plays it takes the input at once, after
 *  starting again on a low-latency context if it played on another (`restart`); else the permission is asked and the
 *  inputs named, and the input closes until Play. */
async function startLive(g: FaustGraph | null, restart: boolean) {
  const ctx = g?.ctx as AudioContext | undefined;
  try {
    if (g) closeLive(); // another device: the old one goes first
    await openLive(ctx?.sampleRate ?? audio?.sampleRate ?? 48_000);
  } catch (e) {
    if ((e as { name?: string }).name !== 'Replaced') faustMessage.value = liveMessage(e);
    return;
  }
  // not playing (and no Play under way, which takes the input): the input closes until Play
  const idle = () => !graph && !['loading', 'compiling', 'checking'].includes(faustPhase.peek());
  if (faustSettings.peek().signal.kind !== 'live' || !g || graph !== g) { if (idle()) closeLive(); return; }
  if (restart && audioHint !== 'interactive') {
    await stopFaust(true, true);
    await playFaust();
    return;
  }
  try { feed(g, faustSettings.peek()); showLatency(g.ctx as AudioContext); }
  catch (e) { faustMessage.value = liveMessage(e); }
}

/** The `circuit` signal chosen: samples the circuit's sources (for the program that plays, else for the circuit as it
 *  is now, to show what will play) and starts them on the graph. */
async function startCircuit(g: FaustGraph | null) {
  const s = faustSession.peek();
  if (!s) return;
  try {
    const d = g ? await circuitDrive(s, s.doc, g.ctx.sampleRate) : await circuitDrive(s, following(s) ? faustExportDoc().doc : s.doc, audio?.sampleRate ?? 48_000);
    if (!g || graph !== g || faustSettings.peek().signal.kind !== 'circuit') return;
    g.setDrive(driveBuffer(g.ctx, d));
    g.setSignal(faustSettings.peek().signal);
  } catch (e) {
    faustMessage.value = `The circuit's sources could not be sampled: ${errText(e)}`;
  }
}

/** The session's program for the circuit as it is now (the one that plays, unless the tab no longer follows the
 *  circuit), compiled at `sr`, with its sliders at the circuit's values. */
async function programNow(sr: number) {
  const s0 = faustSession.peek();
  if (!s0) throw new Error('No Faust program: press Listen in File > Export Faust.');
  const ex = await exportAt(s0, following(s0) ? faustExportDoc().doc : s0.doc, sr);
  const s = sessionAfter(s0, ex);
  const compiled = await compileCached(ex.text, s.base);
  return { s, ex, compiled, controls: valuesFor(compiled.summary.controls, linksOf(compiled, ex).values) };
}

/** Render: the program offline on the circuit's own sources, against the export's model run in Rust and the transient
 *  analysis, at the device's rate. */
export async function renderFaustToScope() {
  if (faustBusy.peek() || !faustSession.peek()) return;
  faustBusy.value = 'render';
  const t0 = performance.now();
  try {
    const sr = (graph?.ctx ?? ensureAudio()).sampleRate;
    const { s, ex, compiled, controls } = await programNow(sr);
    const d = await fetchDrive(s, ex.doc, sr, true);
    const F = await import('@/faust/client');
    const ins = driveInputs(d);
    const r = await F.renderFaust(compiled, sr, ins, ins[0]?.length ?? 0, controls);
    const program = r.rendered.outputs;
    faustRender.value = {
      sr, method: d.method, inputs: d.inputs, outputs: s.outputNames, sine: d.sine, program, model: d.model, tran: d.tran,
      lag: d.lag, from: d.from, figures: renderFigures(program, d), noTran: d.noTran, ms: Math.round(performance.now() - t0),
    };
    if (r.rendered.nonFinite) faustMessage.value = `${s.outputNames[r.rendered.nonFinite.output] ?? 'An output'} gives a value that is not a number after ${(r.rendered.nonFinite.frame / sr * 1000).toFixed(1)} ms of the render.`;
  } catch (e) {
    faustMessage.value = `Render failed: ${errText(e)}`;
  } finally {
    faustBusy.value = '';
  }
}

/** Save WAV: the program offline on the tab's input (WAV_SECONDS of a test signal or of the circuit's sources, a file
 *  whole), its sliders as the tab sets them, every output as a channel of a 32-bit float WAV file at the device's
 *  rate (1.0 is 1 V). */
export async function saveFaustWav() {
  if (faustBusy.peek() || !faustSession.peek() || faustSettings.peek().signal.kind === 'live') return;
  faustBusy.value = 'wav';
  try {
    const sr = (graph?.ctx ?? ensureAudio()).sampleRate;
    const { s, ex, compiled } = await programNow(sr);
    const set = { ...faustSettings.peek(), inputsOn: s.inputNames.map((_, i) => faustSettings.peek().inputsOn[i] ?? true) };
    if (set.signal.kind === 'circuit') await circuitDrive(s, ex.doc, sr);
    const file = faustFile.peek();
    const seconds = set.signal.kind === 'file' && file ? Math.min(WAV_MAX_SECONDS, file.buffer.length / file.buffer.sampleRate) : WAV_SECONDS;
    const frames = Math.max(1, Math.round(seconds * sr));
    const F = await import('@/faust/client');
    const controls = valuesFor(compiled.summary.controls, faustValues.peek());
    const r = await F.renderFaust(compiled, sr, inputSamples(set, compiled.summary.inputs, sr, frames), frames, controls, true);
    if (!r.wav) {
      const nf = r.rendered.nonFinite;
      faustMessage.value = `Not saved: ${nf ? `${s.outputNames[nf.output] ?? 'an output'} gives a value that is not a number after ${(nf.frame / sr * 1000).toFixed(1)} ms` : 'the render gave no samples'}. Lower the input level.`;
      return;
    }
    const { saveUserFile } = await import('@/shell/files');
    const saved = await saveUserFile(`${s.base}.wav`, new Blob([r.wav], { type: 'audio/wav' }), { name: 'WAV audio', extensions: ['wav'] });
    if (saved) {
      const { showToast } = await import('@/state/ui');
      showToast(`Saved "${saved.split(/[\\/]/).pop()}": ${seconds.toFixed(seconds < 10 ? 1 : 0)} s at ${sr} Hz, one channel per output, 1.0 = 1 V.`);
    }
  } catch (e) {
    faustMessage.value = `Save WAV failed: ${errText(e)}`;
  } finally {
    faustBusy.value = '';
  }
}

/** The circuit part a slider writes, when the tab follows the circuit and the part is on the open sheet. */
export function faustLinkedPart(label: string): { part: string; key: string } | null {
  const l = links.find(x => x.part === label);
  if (!l || !following(faustSession.peek())) return null;
  return C.doc.peek().parts.some(p => p.id === l.part) ? { part: l.part, key: l.key } : null;
}

/** Sets a slider of the program (the tab writes the part itself, through the inspector's live path). */
export function setFaustControl(c: FaustControl, value: number) {
  faustValues.value = { ...faustValues.peek(), [c.label]: value };
  sync?.note(c.label, value);
  graph?.setParam(c.path, value);
}

/** Reads an audio file for the `file` signal: decoded at the device's rate, its channels mixed to one. */
export async function loadFaustFile(file: File) {
  const ctx = ensureAudio();
  try {
    const dec = await ctx.decodeAudioData(await file.arrayBuffer());
    const mono = monoMix(Array.from({ length: dec.numberOfChannels }, (_, c) => dec.getChannelData(c)));
    const buffer = ctx.createBuffer(1, Math.max(1, mono.length), dec.sampleRate);
    buffer.copyToChannel(mono, 0);
    faustFile.value = { name: file.name, buffer };
    const set = faustSettings.peek();
    // a new file of the same kind: the source starts again with it
    if (set.signal.kind === 'file') graph?.setSignal(set.signal, buffer);
    setFaustSettings({ signal: { ...set.signal, kind: 'file' } });
    if (faustPhase.peek() === 'error') faustMessage.value = '';
  } catch (e) {
    faustMessage.value = `${file.name} could not be read as audio: ${(e as Error).message || 'unknown format'}.`;
  }
}

/** Closes the Faust tab: stops what plays and releases the audio device. */
export async function closeFaust() {
  stopWatch();
  await stopFaust();
  faustSession.value = null;
  links = []; sync = null;
  drive = null; driveKey = '';
  faustDriveInfo.value = null;
  faustRender.value = null;
  closeLive();
  faustLive.value = null;
  if (audio) { const a = audio; audio = null; void a.close(); }
}
