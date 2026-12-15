// The Web Audio graph that plays a compiled Faust program (proposals/faust-web/PROPOSAL.md, point 3):
//
//   source -> input gain (volts) -> per-input switch -> merger -> Faust node -> node gain -> splitter -> left/right
//        -> meters (V), and -> monitor gain -> clamp ±1 -> out
//   input gain -> input meter (V)
//
// Sample value 1.0 is 1 V in an exported program, and an op-amp at its rails gives 13 V, so nothing reaches the
// speakers without the monitor gain (full scale per volt, low by default, faded in) and the clamp at ±1 (a
// WaveShaperNode, which also gives 0 for a value that is not a number). The meters read the chosen outputs in volts,
// before the monitor gain, and see values that are not numbers. The graph runs on any BaseAudioContext: the page's
// AudioContext, and an OfflineAudioContext in the tests. The Faust node is faustwasm's AudioWorkletNode
// (FaustMonoDspGenerator.createNode) in faustwasm's shared processor module (dist/worklet/faust-processor.js), which
// the app serves as a hashed asset (`workletURL`): one module for every program, added to a context once, and no
// blob: URL, so the CSP's script-src stays 'self' (web/_headers, src-tauri/tauri.conf.json). Its nodes have no
// AudioParams: setParamValue writes a slider by message. A new program of the same inputs and outputs replaces the
// node in place (swap): the two nodes run side by side for SWAP_SECONDS while their node gains cross, then the old
// one goes.
// The `circuit` signal is a buffer of one channel per program input (the circuit's own sources, in volts): a splitter
// takes it past the input gain, each channel to its input's switch. The `live` signal is a MediaStream (live.ts) on the
// page's AudioContext: one of its channels, or their mean, goes through the input gain like a file.
import { FaustMonoDspGenerator } from '@grame/faustwasm/dist/esm/index.js';
import workletURL from '@grame/faustwasm/dist/worklet/faust-processor.js?url';
import type { FaustCompiled } from './compile';
import { loopFrames, signalSamples, type SignalSpec } from './signals';

/** Fade of the monitor gain when the program starts, stops or the level changes. */
export const FADE_SECONDS = 0.05;
/** Crossfade between the old and the new node of a swap. */
export const SWAP_SECONDS = 0.02;

/** The peak voltages of the left and right outputs and of the input (after the input gain: 0 for the `circuit`
 *  signal, which bypasses it), and whether an output was not a number. */
export interface Peaks { left: number; right: number; input: number; nonFinite: boolean }

/** Which channel of a live input feeds the program: the first, the second, or their mean. */
export type LiveChannel = 'mix' | 0 | 1;

export const dbToGain = (db: number) => (db <= -120 ? 0 : 10 ** (db / 20));

export class FaustGraph {
  readonly ctx: BaseAudioContext;
  readonly inputs: number;
  readonly outputs: number;
  private current: AudioWorkletNode;
  private nodeGain: GainNode;
  private source: AudioScheduledSourceNode | null = null;
  /** Nodes that go with the source when it is replaced: a splitter, a live input's node. */
  private extra: AudioNode[] = [];
  private live: MediaStream | null = null;
  private liveChannel: LiveChannel = 'mix';
  private file: AudioBuffer | null = null;
  private drive: AudioBuffer | null = null;
  private readonly inputGain: GainNode;
  private readonly inMerger: ChannelMergerNode;
  private readonly switches: GainNode[];
  private readonly splitter: ChannelSplitterNode;
  private readonly merger: ChannelMergerNode;
  private readonly meters: [AnalyserNode, AnalyserNode];
  private readonly inMeter: AnalyserNode;
  private readonly monitor: GainNode;
  private readonly clamp: WaveShaperNode;
  private readonly buf: Float32Array<ArrayBuffer>;
  private route: [number, number] = [0, 0];
  private spec: SignalSpec | null = null;
  private monitorDb = -20;

  private running = false;
  /** Resolved by dispose: it ends a swap that still waits for its new node. */
  private closed = false;
  private close!: () => void;
  private readonly closing = new Promise<void>(res => { this.close = () => { this.closed = true; res(); }; });

  private constructor(ctx: BaseAudioContext, node: AudioWorkletNode, inputs: number, outputs: number) {
    this.ctx = ctx; this.current = node; this.inputs = inputs; this.outputs = outputs;
    this.inputGain = ctx.createGain();
    this.switches = Array.from({ length: inputs }, () => ctx.createGain());
    this.inMerger = ctx.createChannelMerger(Math.max(1, inputs));
    this.switches.forEach((g, i) => { this.inputGain.connect(g); g.connect(this.inMerger, 0, i); });
    if (inputs > 0) this.inMerger.connect(node);
    this.splitter = ctx.createChannelSplitter(Math.max(1, outputs));
    this.nodeGain = ctx.createGain();
    node.connect(this.nodeGain).connect(this.splitter);
    this.merger = ctx.createChannelMerger(2);
    this.meters = [ctx.createAnalyser(), ctx.createAnalyser()];
    this.inMeter = ctx.createAnalyser();
    for (const m of [...this.meters, this.inMeter]) m.fftSize = 2048;
    this.inputGain.connect(this.inMeter);
    this.buf = new Float32Array(2048);
    this.monitor = ctx.createGain();
    this.monitor.gain.value = 0;
    this.clamp = ctx.createWaveShaper();
    this.clamp.curve = new Float32Array([-1, 1]);
    this.clamp.oversample = 'none';
    this.merger.connect(this.monitor).connect(this.clamp).connect(ctx.destination);
    this.setOutputs(0, Math.min(1, outputs - 1));
  }

  /** Builds the graph of a compiled program on `ctx`. The node starts with the program's initial control values. */
  static async create(ctx: BaseAudioContext, p: FaustCompiled, name: string): Promise<FaustGraph> {
    return new FaustGraph(ctx, await makeNode(ctx, p, name), p.summary.inputs, p.summary.outputs);
  }

  /** The program's node as it plays now (a swap replaces it). */
  get node(): AudioWorkletNode { return this.current; }

  /** Whether `p` can replace the program in place: the same numbers of inputs and outputs. */
  fits(p: FaustCompiled) { return p.summary.inputs === this.inputs && p.summary.outputs === this.outputs; }

  /** Replaces the program by `p` (which `fits`), its sliders at `values` (path to value): the new node starts at
   *  `when`, the two cross over SWAP_SECONDS, then the old node is disconnected. Resolves once the new node has
   *  taken `values` and is ready to play, or once the graph is disposed (the new node is dropped). */
  async swap(p: FaustCompiled, name: string, values: Record<string, number> = {}, when?: number): Promise<void> {
    if (!this.fits(p)) throw new Error('the new program has other inputs or outputs');
    const node = await makeNode(this.ctx, p, name);
    // the worklet applies a slider write when it reads its messages; wait for it before the node runs, or an
    // OfflineAudioContext can render past the swap before the write arrives and the new program plays its defaults
    await Promise.race([setParams(node, p, values), this.closing]);
    if (this.closed) { (node as unknown as { destroy?: () => void }).destroy?.(); return; }
    const t = Math.max(when ?? 0, this.ctx.currentTime);
    const old = this.current, oldGain = this.nodeGain, ng = this.ctx.createGain();
    ng.gain.setValueAtTime(0, t);
    ng.gain.linearRampToValueAtTime(1, t + SWAP_SECONDS);
    oldGain.gain.setValueAtTime(1, t);
    oldGain.gain.linearRampToValueAtTime(0, t + SWAP_SECONDS);
    if (this.inputs > 0) this.inMerger.connect(node);
    node.connect(ng).connect(this.splitter);
    this.current = node; this.nodeGain = ng;
    // the old node goes once the audio clock is past the crossfade (a silent source ends there)
    const tick = this.ctx.createConstantSource();
    tick.offset.value = 0;
    tick.connect(oldGain);
    tick.onended = () => { tick.disconnect(); old.disconnect(); oldGain.disconnect(); (old as unknown as { destroy?: () => void }).destroy?.(); };
    tick.start(t);
    tick.stop(t + SWAP_SECONDS + 0.01);
  }

  /** Which inputs get the signal (the others get silence). */
  setInputs(on: boolean[]) { this.switches.forEach((g, i) => { g.gain.value = on[i] ? 1 : 0; }); }

  /** Which program outputs go to the left and the right channel (and to the two meters). */
  setOutputs(left: number, right: number) {
    const clampIdx = (k: number) => Math.max(0, Math.min(this.outputs - 1, k));
    this.route = [clampIdx(left), clampIdx(right)];
    this.splitter.disconnect();
    this.splitter.connect(this.merger, this.route[0], 0);
    this.splitter.connect(this.merger, this.route[1], 1);
    this.splitter.connect(this.meters[0], this.route[0]);
    this.splitter.connect(this.meters[1], this.route[1]);
  }

  setParam(path: string, value: number) { setParamOf(this.current, path, value); }

  /** The buffer of the `circuit` signal: one channel per program input, in volts. Takes effect at the next setSignal. */
  setDrive(b: AudioBuffer | null) { this.drive = b; }

  /** The stream of the `live` signal and the channel taken from it. Takes effect at the next setSignal. */
  setLive(stream: MediaStream | null, channel: LiveChannel = 'mix') { this.live = stream; this.liveChannel = channel; }

  /** The input signal: replaces the source, at `when` (context time). A `file` signal plays `file` in a loop, its full
   *  scale at the level in volts (the last file given, if none); `circuit` plays the drive (setDrive) in a loop; `live`
   *  takes the stream (setLive), its full scale at the level in volts, and starts at once. */
  setSignal(spec: SignalSpec, file?: AudioBuffer | null, when = this.ctx.currentTime) {
    const old = this.source, oldExtra = this.extra;
    this.source = null;
    this.extra = [];
    this.spec = spec;
    if (file !== undefined) this.file = file;
    this.inputGain.gain.setValueAtTime(spec.volts, when);
    let src: AudioScheduledSourceNode | null = null;
    if (spec.kind === 'live') {
      if (this.live) {
        const m = (this.ctx as AudioContext).createMediaStreamSource(this.live);
        this.extra.push(m);
        if (this.liveChannel === 'mix') m.connect(this.inputGain); // a merger input takes the mean of the channels
        else {
          const sp = this.ctx.createChannelSplitter(2);
          m.connect(sp);
          sp.connect(this.inputGain, this.liveChannel);
          this.extra.push(sp);
        }
      }
    } else if (spec.kind === 'sine') {
      const o = this.ctx.createOscillator();
      o.type = 'sine'; o.frequency.value = spec.freq;
      src = o;
    } else if (spec.kind === 'file' || spec.kind === 'circuit') {
      const s = this.ctx.createBufferSource();
      s.buffer = spec.kind === 'file' ? this.file : this.drive; s.loop = true;
      src = s;
    } else {
      const sr = this.ctx.sampleRate, n = loopFrames(spec.kind, sr);
      const b = this.ctx.createBuffer(1, n, sr);
      b.copyToChannel(signalSamples(spec.kind, sr, n), 0);
      const s = this.ctx.createBufferSource();
      s.buffer = b; s.loop = true;
      src = s;
    }
    if (src && spec.kind === 'circuit') {
      const sp = this.ctx.createChannelSplitter(Math.max(1, this.inputs));
      src.connect(sp);
      this.switches.forEach((g, i) => sp.connect(g, i));
      this.extra.push(sp);
    } else if (src) src.connect(this.inputGain);
    if (src && this.running) src.start(when);
    this.source = src;
    const drop = () => { old?.disconnect(); oldExtra.forEach(n => n.disconnect()); };
    if (old) { try { old.stop(when); } catch { /* not started */ } old.onended = drop; }
    else if (oldExtra.length) setTimeout(drop, Math.max(0, when - this.ctx.currentTime) * 1000);
  }

  /** The input level alone, in volts peak. */
  setVolts(volts: number) {
    if (this.spec) this.spec = { ...this.spec, volts };
    this.inputGain.gain.setTargetAtTime(volts, this.ctx.currentTime, 0.01);
  }

  /** The monitor level, in dB of full scale per volt. */
  setMonitor(db: number) {
    this.monitorDb = db;
    if (this.running) this.monitor.gain.setTargetAtTime(dbToGain(db), this.ctx.currentTime, FADE_SECONDS / 3);
  }

  /** Starts the signal and fades the monitor in. */
  start(when = this.ctx.currentTime) {
    if (this.running) return;
    this.running = true;
    this.source?.start(when);
    const g = this.monitor.gain;
    g.cancelScheduledValues(when);
    g.setValueAtTime(0, when);
    g.linearRampToValueAtTime(dbToGain(this.monitorDb), when + FADE_SECONDS);
  }

  /** Fades out and stops the signal; resolves once the fade is over. */
  stop(): Promise<void> {
    if (!this.running) return Promise.resolve();
    this.running = false;
    const t = this.ctx.currentTime, g = this.monitor.gain;
    g.cancelScheduledValues(t);
    g.setValueAtTime(g.value, t);
    g.linearRampToValueAtTime(0, t + FADE_SECONDS);
    try { this.source?.stop(t + FADE_SECONDS); } catch { /* not started */ }
    return new Promise(res => setTimeout(res, FADE_SECONDS * 1000 + 20));
  }

  /** Cuts the output at once (a value that is not a number reached a meter). */
  mute() {
    this.running = false;
    this.monitor.gain.cancelScheduledValues(0);
    this.monitor.gain.value = 0;
    try { this.source?.stop(); } catch { /* not started */ }
  }

  /** The peak voltages of the left and right outputs and of the input over the meters' last 2048 samples. */
  peaks(): Peaks {
    let nonFinite = false;
    const peak = (m: AnalyserNode, out = true) => {
      m.getFloatTimeDomainData(this.buf);
      let p = 0;
      for (let i = 0; i < this.buf.length; i++) {
        const v = this.buf[i];
        if (!Number.isFinite(v)) { if (out) nonFinite = true; continue; }
        const a = v < 0 ? -v : v;
        if (a > p) p = a;
      }
      return p;
    };
    const left = peak(this.meters[0]), right = this.route[1] === this.route[0] ? left : peak(this.meters[1]);
    return { left, right, input: peak(this.inMeter, false), nonFinite };
  }

  /** Disconnects everything; the graph cannot be used again. */
  dispose() {
    this.close();
    this.mute();
    for (const n of [this.source, ...this.extra, this.inputGain, ...this.switches, this.inMerger, this.current, this.nodeGain, this.splitter, this.merger, ...this.meters, this.inMeter, this.monitor, this.clamp]) n?.disconnect();
    (this.current as unknown as { destroy?: () => void }).destroy?.();
  }
}

async function makeNode(ctx: BaseAudioContext, p: FaustCompiled, name: string): Promise<AudioWorkletNode> {
  const gen = new FaustMonoDspGenerator();
  const node = await gen.createNode(ctx, { name, factory: { module: p.module, json: p.json, shaKey: p.shaKey, soundfiles: {} }, workletURL });
  if (!node) throw new Error('faustwasm could not start the program in the audio device.');
  return node as unknown as AudioWorkletNode;
}

const setParamOf = (node: AudioWorkletNode, path: string, value: number) => (node as unknown as { setParamValue(p: string, v: number): void }).setParamValue(path, value);

/** Writes a new node's sliders and resolves once the worklet has echoed each write it applied. The node's input
 *  parameter handler hears each write the DSP applies (`in-param`), so the echo says the value is in the program
 *  before the node runs. A path that is not a control of the program is still sent and warned about by faustwasm,
 *  and is not waited for. A program that crashed sends no echo: its `processorerror` ends the wait. */
function setParams(node: AudioWorkletNode, p: FaustCompiled, values: Record<string, number>): Promise<void> {
  const known = new Set(p.summary.controls.map(c => c.path));
  const pending = new Set(Object.keys(values).filter(path => known.has(path)));
  if (!pending.size) {
    for (const [path, v] of Object.entries(values)) setParamOf(node, path, v);
    return Promise.resolve();
  }
  return new Promise<void>(res => {
    node.addEventListener('processorerror', () => res(), { once: true });
    (node as unknown as { setInputParamHandler(h: (path: string, value: number) => void): void })
      .setInputParamHandler(path => { if (pending.delete(path) && !pending.size) res(); });
    for (const [path, v] of Object.entries(values)) setParamOf(node, path, v);
  });
}
