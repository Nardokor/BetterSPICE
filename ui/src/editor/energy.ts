// Energy view: where the power of a running circuit comes from and where it goes. Pure functions and one meter class
// with no signals and no DOM, so node tests load it as it is. state/energy.ts drives the meter from the live frame,
// editor.ts draws it, the ledger panel and the get_energy tool read it.
//
// Everything comes from what the engine already exposes for every frame: the voltage of every net, the current into
// every pin of every part, the current in every wire. Power into a part is the sum of (pin current x pin voltage),
// which is how the Inspector and the Measurements table read it, so a part with negative power delivers it.
//
// Sign conventions (power ABSORBED by the part, positive = takes power from the circuit):
//   source    p < 0 while it delivers. A power flag with a voltage is one too: no pin current of its own, so it gives what
//             the parts and sheet boxes on its net take. Input power is the sum of -p over the sources (net: a charging battery counts negative).
//   load      p > 0. Output power. LEDs, lamps, motors, speakers, and a resistor named like a load (RL, RLOAD, ...).
//   loss      resistors, switches, diodes, transistors, regulators, ICs: whatever they absorb ends as heat.
//   cap / ind absorbed power splits into the series loss (ESR, DCR, parallel loss) and the rate the stored energy changes.
//   (a part with its loss model on also adds switching heat, `p_sw`, which its pins do not carry: a row of its own)
//   magnetic  transformers and chokes: whatever they absorb is counted as stored change (their energy is not modelled).
//   module    a sheet box: its pins' net power.
import { bypassOf } from './bypass';
import type { BscDoc, BscPart, Pt } from '../engine/types';
import { pkey, sheetPinAt } from '../engine/types';
import { parseEng } from '../engine/format';
import { powerFlagVoltage } from '../engine/powerSource';

export type Role = 'source' | 'load' | 'loss' | 'cap' | 'ind' | 'magnetic' | 'module' | 'skip';

const SOURCES = new Set(['vdc', 'vsin', 'vpulse', 'vsquare', 'vfunc', 'ifunc', 'vpwl', 'idc', 'isin', 'vcvs', 'vccs', 'ccvs', 'cccs', 'battery', 'solar']);
const LOADS = new Set(['led', 'led_rgb', 'led_bar', 'lamp', 'dcmotor', 'solenoid', 'buzzer', 'speaker', 'stepper', 'servo', 'bldc', 'peltier', 'seg7', 'seg7x4', 'ledmatrix', 'display', 'ws2812']);
const MAGNETIC = new Set(['xfmr', 'xfmr_wdg', 'xfmr_multi', 'cmc']);
/** a resistor that is the circuit's load by its name: RL, RL1, RLOAD, R_LOAD, LOAD, Rload2 ... */
const LOAD_ID = /^(?:R_?)?(?:L|LOAD|LD|LOAD_?\d*)\d*$/i;
/** A load chosen by hand for this session (the ledger's Load toggle): id -> true / false. Overrides the part's own `load` flag. */
export type LoadOverride = ReadonlyMap<string, boolean>;

function num(p: Record<string, unknown> | undefined, k: string, def: number): number {
  const v = p?.[k];
  if (v === undefined || v === null || v === '') return def;
  const x = typeof v === 'string' ? parseEng(v) : Number(v);
  return Number.isFinite(x) ? x : def;
}

export interface PartInfo {
  role: Role;
  /** C (F) or L (H) */
  val: number;
  /** ESR (cap) or DCR (ind), ohms */
  series: number;
  /** inductor parallel loss resistance, ohms (Infinity: none) */
  rp: number;
  /** coupled inductors (the two-winding transformer): primary, secondary, mutual inductance */
  mag?: { l1: number; l2: number; m: number };
  /** the part's stored energy is known (capacitor, inductor, two-winding transformer) */
  hasEnergy: boolean;
}

/** What a part is for the ledger. `over`: a Load toggle set this session. */
export function classify(part: Pick<BscPart, 'id' | 'type' | 'p'> & { [k: string]: unknown }, over?: LoadOverride): PartInfo {
  const t = part.type, p = part.p as Record<string, unknown> | undefined;
  const base: PartInfo = { role: 'loss', val: 0, series: 0, rp: Infinity, hasEnergy: false };
  // a bypassed part is not simulated: it draws no power and holds no energy (editor/bypass.ts)
  if (t === 'gnd' || bypassOf(part)) return { ...base, role: 'skip' };
  if (SOURCES.has(t)) return { ...base, role: 'source' };
  if (t === 'cap') return { ...base, role: 'cap', val: Math.max(0, num(p, 'c', 1e-6)), series: Math.max(0, num(p, 'esr', 0)), hasEnergy: true };
  if (t === 'ind') {
    const rp = num(p, 'rp', Infinity);
    return { ...base, role: 'ind', val: Math.max(0, num(p, 'l', 1e-3)), series: Math.max(0, num(p, 'dcr', 0)), rp: rp > 0 ? rp : Infinity, hasEnergy: true };
  }
  if (t === 'xfmr') {
    // the engine's coupled inductors: lp, ls = lp ratio^2, M = k sqrt(lp ls), no winding resistance
    const l1 = Math.max(0, num(p, 'lp', 1e-3)), ratio = num(p, 'ratio', 1), k = Math.min(0.999999, Math.max(0, num(p, 'k', 0.999)));
    const l2 = l1 * ratio * ratio;
    return { ...base, role: 'magnetic', mag: { l1, l2, m: k * Math.sqrt(l1 * l2) }, hasEnergy: true };
  }
  if (MAGNETIC.has(t)) return { ...base, role: 'magnetic' };
  let isLoad = LOADS.has(t);
  if (t === 'res' || t === 'pot' || t === 'rnet') {
    const flag = over?.get(part.id) ?? (typeof p?.load === 'boolean' ? p.load : undefined);
    const named = LOAD_ID.test(part.id) || /load/i.test(String(part.label ?? p?.label ?? p?.name ?? ''));
    isLoad = flag ?? (t === 'res' && named);
  } else {
    const flag = over?.get(part.id) ?? (typeof p?.load === 'boolean' ? p.load : undefined);
    if (flag !== undefined) isLoad = flag;
  }
  return { ...base, role: isLoad ? 'load' : 'loss' };
}

/** Stored energy of a capacitor: 1/2 C Vc^2 with Vc the voltage on the capacitance itself (the pins minus the ESR drop). */
export function capEnergy(c: number, vPins: number, iPin: number, esr = 0): number {
  const vc = vPins - iPin * esr;
  return 0.5 * c * vc * vc;
}
/** Stored energy of an inductor: 1/2 L I^2 with I the current in the coil (the pin current minus the parallel loss current). */
export function indEnergy(l: number, iPin: number, vPins = 0, rp = Infinity): number {
  const il = Number.isFinite(rp) ? iPin - vPins / rp : iPin;
  return 0.5 * l * il * il;
}

/** Power into one part from its pin voltages and currents (current INTO the pin). Non-finite pins are skipped. */
export function pinPower(v: ArrayLike<number>, i: ArrayLike<number>): number {
  let s = 0;
  for (let k = 0; k < i.length; k++) {
    const a = i[k], b = v[k];
    if (Number.isFinite(a) && Number.isFinite(b)) s += a * b;
  }
  return s;
}

/** Split of the power a part absorbs: `loss` ends as heat, `stored` charges a field. Their sum is `p`. */
export function splitPower(info: PartInfo, p: number, vPins: number, iPin: number, iSec = 0): { loss: number; stored: number; energy: number } {
  switch (info.role) {
    case 'cap': { const loss = iPin * iPin * info.series; return { loss, stored: p - loss, energy: capEnergy(info.val, vPins, iPin, info.series) }; }
    case 'ind': {
      const loss = iPin * iPin * info.series + (Number.isFinite(info.rp) ? (vPins * vPins) / info.rp : 0);
      return { loss, stored: p - loss, energy: indEnergy(info.val, iPin, vPins, info.rp) };
    }
    case 'magnetic': return { loss: 0, stored: p, energy: info.mag ? 0.5 * info.mag.l1 * iPin * iPin + 0.5 * info.mag.l2 * iSec * iSec + info.mag.m * iPin * iSec : NaN };
    case 'source': return { loss: 0, stored: 0, energy: NaN };
    default: return { loss: p, stored: 0, energy: NaN };
  }
}

/* ------------------------------------------------------------------------------------------------- ledger */
/** `pick`: what a click on the row selects, when that is not the part `id` (a power flag). */
export interface LedgerRow { pick?: string; id: string; type: string; role: Role; p: number; loss: number; stored: number; energy: number | null;
  /** switching loss of a loss-model part (W): heat on top of `p`, which the source of the ideal circuit does not deliver */
  sw?: number }
export interface Ledger {
  t: number;
  mode: 'instant' | 'average';
  /** net power the sources deliver (W) */
  input: number;
  /** power taken by the loads (W) */
  load: number;
  /** heat in everything else, series ESR / DCR of capacitors and inductors included (W) */
  loss: number;
  /** switching loss of the loss-model parts (W), not part of `input`; null when no part has one */
  switching: number | null;
  /** rate the stored energy changes: power into capacitors, inductors and magnetics less their series loss (W) */
  stored: number;
  /** input - load - loss - stored (W): zero when every pin current of the circuit is accounted for */
  residual: number;
  /** |residual| as a fraction of the gross power moving (the sum of |p| over the parts, halved) */
  residualRel: number;
  balanced: boolean;
  /** load / (input + switching), null when there is no load marked or no net input */
  efficiency: number | null;
  /** half the sum of |p| over all parts */
  gross: number;
  /** independent check: the rate of change of the stored energy (1/2 C V^2, 1/2 L I^2, the transformer's) from successive frames,
   *  against the power into those parts. `rel` is the difference as a fraction of the gross power: large when the frames are too far apart */
  check: { storedPower: number; dEdt: number; diff: number; rel: number } | null;
  /** energy held now by capacitors and inductors (J) */
  energy: number;
  /** per part, biggest |p| first */
  rows: LedgerRow[];
  /** false when the averages cannot be trusted at this timebase (see `reason`): the panel and get_energy then give no figures */
  measurable: boolean;
  reason?: string;
  /** parts that contribute nothing because their pins have no current or net in the frame */
  unread: string[];
}

/** Residual below this fraction of the gross power counts as balanced (the solver's own tolerance is 1e-3 on currents). */
export const BALANCE_TOL = 1e-3;
/** Average-mode tests of sumLedger: the energy check may differ by this fraction of the gross power, a dissipating part may be this far negative. */
export const CHECK_TOL = 0.05, HEAT_TOL = 0.02;

/** The ledger sums of per-part figures. Pure, so tests can feed synthetic data. */
export function sumLedger(rows: LedgerRow[], t: number, mode: 'instant' | 'average', check: Ledger['check'], unread: string[] = []): Ledger {
  let input = 0, load = 0, loss = 0, stored = 0, gross = 0, energy = 0, switching: number | null = null;
  for (const r of rows) {
    if (!Number.isFinite(r.p)) continue;
    gross += Math.abs(r.p);
    switch (r.role) {
      case 'source': input -= r.p; break;
      case 'load': load += r.p; break;
      case 'cap': case 'ind': loss += r.loss; stored += r.stored; break;
      case 'magnetic': stored += r.stored; break;
      default: loss += r.p; break;
    }
    if (r.energy !== null && Number.isFinite(r.energy)) energy += r.energy;
    if (r.sw !== undefined && Number.isFinite(r.sw)) switching = (switching ?? 0) + r.sw;
  }
  gross /= 2;
  if (check) check = { ...check, rel: gross > 0 ? Math.abs(check.diff) / gross : 0 };
  const residual = input - load - loss - stored;
  const residualRel = gross > 0 ? Math.abs(residual) / gross : 0;
  const sorted = rows.slice().sort((a, b) => Math.abs(b.p + (b.sw ?? 0)) - Math.abs(a.p + (a.sw ?? 0)));
  // An average over frames is only as good as the engine's steps are fine against the switching edges. Two tests catch the
  // bad cases: the stored energy must change the way the power into the capacitors and inductors says, and nothing that only
  // dissipates may give power on average (a switch or a diode with negative average heat is the edges attributed to the
  // wrong part). Instant values are single frames and are not tested.
  let measurable = true, reason: string | undefined;
  if (mode === 'average') {
    const neg = rows.filter(r => r.role === 'loss' && r.p < -HEAT_TOL * gross).map(r => r.id);
    if (check && check.rel > CHECK_TOL) {
      measurable = false;
      reason = `The energy held by the capacitors and inductors does not change at the rate the power into them gives (off by ${(check.rel * 100).toFixed(0)} % of the power moving): the engine's steps are too coarse for this circuit's switching edges.`;
    } else if (input > 0 && load / input > 1.03) {
      measurable = false;
      reason = `The output reads ${(load / input * 100).toFixed(0)} % of the input, which no circuit does: the frames do not catch its switching edges at this step size.`;
    } else if (neg.length) {
      measurable = false;
      reason = `${neg.slice(0, 3).join(', ')} would show negative average heat: the energy of the switching edges lands on the wrong parts at this step size.`;
    }
  }
  return {
    measurable, reason,
    t, mode, input, load, loss, switching, stored, residual, residualRel, balanced: residualRel <= BALANCE_TOL || Math.abs(residual) < 1e-12,
    efficiency: input > 0 && load > 0 ? load / (input + (switching ?? 0)) : null, gross, check, energy, rows: sorted, unread,
  };
}

/* ------------------------------------------------------------------------------------------------- scale */
/** Width in px of a flow band for power `p` against the reference `ref` (the biggest power on screen): log scale over three
 *  decades, 1.2 px at the bottom to `max` px at the reference. 0 below the bottom (not drawn). */
export function bandWidth(p: number, ref: number, max = 9): number {
  const a = Math.abs(p);
  if (!(ref > 0) || !(a > ref * 1e-3)) return 0;
  const k = Math.min(1, Math.log10(a / ref) / 3 + 1);
  return 1.2 + (max - 1.2) * k;
}

/* ------------------------------------------------------------------------------------------------- meter */
interface Plan {
  doc: BscDoc;
  nop: Map<string, number>;
  ids: string[];
  info: PartInfo[];
  /** per part, per pin: engine net or -1 */
  pinNet: Int32Array[];
  wireA: Int32Array;
  /** the supplies of the power flags with a voltage, one per net; their figures follow the parts' in the arrays, `ids` and `info` */
  flags: { net: number; pick: string; pins: [number, number][]; boxes: Pt[] }[];
  modules: { id: string; pts: Pt[]; pinNet: Int32Array }[];
  over: LoadOverride | undefined;
}

export interface EFrame {
  t: number;
  nodeV: ArrayLike<number>;
  pinI: ArrayLike<number>[];
  netOfPoint: Map<string, number>;
  /** current in each wire of the doc, positive from end a to end b */
  wireI?: ArrayLike<number>;
  /** current into each pin of the sheet boxes of the sheet on screen ("x,y" -> A) */
  pinCur?: Map<string, number>;
  /** the parts' own readouts; a loss-model part's `p_sw` is its average switching loss (W) */
  extra?: Record<string, Record<string, number>>;
}

const netOf = (nop: Map<string, number>, x: number, y: number) => nop.get(pkey(x, y)) ?? -1;

export function buildPlan(doc: BscDoc, nop: Map<string, number>, over?: LoadOverride): Plan {
  const n = doc.parts.length;
  const info: PartInfo[] = new Array(n), pinNet: Int32Array[] = new Array(n), ids: string[] = new Array(n);
  for (let k = 0; k < n; k++) {
    const part = doc.parts[k];
    ids[k] = part.id;
    info[k] = classify(part, over);
    const pn = new Int32Array(part.pins.length);
    for (let j = 0; j < pn.length; j++) pn[j] = netOf(nop, part.pins[j][0], part.pins[j][1]);
    pinNet[k] = pn;
  }
  const wireA = new Int32Array(doc.wires.length);
  doc.wires.forEach((w, i) => { const a = netOf(nop, w[0], w[1]); wireA[i] = a >= 0 ? a : netOf(nop, w[2], w[3]); });
  const modules: Plan['modules'] = [];
  for (const sh of doc.sheets ?? []) {
    if (!sh.doc) continue;
    const pts = (sh.pins ?? []).map(sp => sheetPinAt(sh, sp));
    modules.push({ id: sh.id, pts, pinNet: Int32Array.from(pts, q => netOf(nop, q[0], q[1])) });
  }
  const flags: Plan['flags'] = [];
  for (const pw of doc.power ?? []) {
    const net = powerFlagVoltage(pw) === null ? -1 : netOf(nop, pw.at[0], pw.at[1]);
    if (net < 0 || flags.some(q => q.net === net)) continue;
    const pins: [number, number][] = [];
    for (let k = 0; k < n; k++) pinNet[k].forEach((q, j) => { if (q === net) pins.push([k, j]); });
    flags.push({ net, pick: `pw:${pw.net}@${pw.at[0]},${pw.at[1]}`, pins, boxes: modules.flatMap(m => m.pts.filter((_, j) => m.pinNet[j] === net)) });
    ids.push(pw.net); info.push({ role: 'source', val: 0, series: 0, rp: Infinity, hasEnergy: false });
  }
  return { doc, nop, ids, info, pinNet, wireA, flags, modules, over };
}

const sameIds = (a: string[], b: string[]) => a.length === b.length && a.every((x, i) => x === b[i]);

/** Time constant of the moving average (s of wall time; the dense path turns it into simulated time), of the peak the stored-energy
 *  fill is measured against, and of the reference powers the band widths and the heat are scaled to. */
export const AVG_TAU = 1;
export const PEAK_TAU = 30;
export const REF_TAU = 4;

/**
 * Runs on the live frames (state/energy.ts): per part the power, its loss / stored split and the stored energy, and per
 * wire the power it carries. Keeps the instant values and a moving average of them (an exponential average with the same
 * weights for every figure, so the ledger of the averages balances as the ledger of one frame does).
 *
 * Two ways in. `pushDense` takes the frames the engine stored between two UI frames (a hundred or more per refresh, close
 * enough together to follow a switching cycle) and weights them by simulated time: use it whenever they are available.
 * `push` takes the one frame the UI shows (about 60 a second, the same few moments of a cycle when its frequency divides the
 * frame rate), and is the fallback while paused or when the engine has stored nothing. Allocation-free after the plan is built.
 */
export class EnergyMeter {
  plan: Plan | null = null;
  /** frames the parts have taken in since the last reset */
  frames = 0;
  /** simulated time of the last frame the parts took in */
  t = NaN;
  private wall = NaN;
  // per part: instant (i) and averaged (a). The average is two exponential stages in a row (the *1 arrays are the first):
  // one stage leaves the last switching cycle's ripple in the figure (a few percent at a hundred cycles of window), two cut it to a hundredth
  pI = new Float64Array(0); pA = new Float64Array(0); p1 = new Float64Array(0);
  lossI = new Float64Array(0); lossA = new Float64Array(0); loss1 = new Float64Array(0);
  stI = new Float64Array(0); stA = new Float64Array(0); st1 = new Float64Array(0);
  eI = new Float64Array(0); eA = new Float64Array(0); e1 = new Float64Array(0);
  ePeak = new Float64Array(0);
  /** parts without pin currents in the frame */
  private unreadMask = new Uint8Array(0);
  // per wire
  wI = new Float64Array(0); wA = new Float64Array(0); w1 = new Float64Array(0);
  private wallW = NaN;
  /** switching loss per loss-model part (W), the engine's own average over the last switching period */
  private sw = new Map<string, number>();
  // per module
  mI = new Float64Array(0); mA = new Float64Array(0); m1 = new Float64Array(0);
  /** reference powers for the band scale and the heat: sticky maxima of what is on screen */
  wireRef = 0; partRef = 0; lossRef = 0;
  // scalars for the energy check: power into capacitors + inductors (mid-point of two frames), and d/dt of their energy between the frames
  private ciI = 0; ciA = 0; ci1 = 0; deI = 0; deA = 0; de1 = 0;
  private ciPrev = NaN;
  /** run time and wall time of the first frame since the last reset: the average is a plain mean until its window has filled */
  private t0 = NaN; private wall0 = NaN;
  private ePrevTotal = NaN; private tPrev = NaN;
  private haveCheck = false;

  reset() {
    this.frames = 0; this.t = NaN; this.t0 = NaN; this.wall0 = NaN; this.wall = NaN; this.wallW = NaN; this.ePrevTotal = NaN; this.tPrev = NaN; this.ciPrev = NaN; this.haveCheck = false;
    this.wireRef = this.partRef = this.lossRef = 0;
    for (const a of [this.pI, this.pA, this.p1, this.lossI, this.lossA, this.loss1, this.stI, this.stA, this.st1, this.eI, this.eA, this.e1, this.ePeak, this.wI, this.wA, this.w1, this.mI, this.mA, this.m1]) a.fill(0);
    this.ciA = this.ci1 = this.deA = this.de1 = 0;
    this.sw.clear();
  }

  /** Make the arrays fit a new plan; keep the figures when the same parts are still there (a value edit), else start over. */
  private fit(plan: Plan) {
    const old = this.plan;
    const keep = old && sameIds(old.ids, plan.ids) && old.doc.wires.length === plan.doc.wires.length && old.modules.length === plan.modules.length;
    this.plan = plan;
    if (keep) return;
    const n = plan.ids.length, w = plan.doc.wires.length, m = plan.modules.length;
    this.pI = new Float64Array(n); this.pA = new Float64Array(n); this.p1 = new Float64Array(n);
    this.lossI = new Float64Array(n); this.lossA = new Float64Array(n); this.loss1 = new Float64Array(n);
    this.stI = new Float64Array(n); this.stA = new Float64Array(n); this.st1 = new Float64Array(n);
    this.eI = new Float64Array(n); this.eA = new Float64Array(n); this.e1 = new Float64Array(n); this.ePeak = new Float64Array(n);
    this.unreadMask = new Uint8Array(n);
    this.wI = new Float64Array(w); this.wA = new Float64Array(w); this.w1 = new Float64Array(w);
    this.mI = new Float64Array(m); this.mA = new Float64Array(m); this.m1 = new Float64Array(m);
    this.reset();
  }

  private prepare(doc: BscDoc, nop: Map<string, number>, over?: LoadOverride): Plan {
    const plan = this.plan;
    if (!plan || plan.doc !== doc || plan.nop !== nop || plan.over !== over) this.fit(buildPlan(doc, nop, over));
    return this.plan!;
  }

  /** Feed the frame the UI shows. `wallMs`: a monotonic clock in ms (performance.now()). `partsToo` false: the wires only (the
   *  parts come from pushDense). Returns false when the frame was a repeat of the last moment. */
  push(doc: BscDoc, f: EFrame, wallMs: number, over?: LoadOverride, partsToo = true): boolean {
    const plan = this.prepare(doc, f.netOfPoint, over);
    this.sw.clear();
    if (f.extra) for (const id of plan.ids) { const x = f.extra[id]?.p_sw; if (typeof x === 'number') this.sw.set(id, x); }
    const dtWall = Number.isFinite(this.wall) ? Math.max(0, (wallMs - this.wall) / 1000) : Infinity;
    let fresh = true;
    // (a frame older than the last one the parts took in is the display frame behind the engine's stored ones: the wires only)
    if (partsToo && !(f.t < this.t)) {
      const repeat = f.t === this.t && this.frames > 0;
      // a repeat of the same moment (paused, a value edit) refreshes the instant figures and takes them as the average
      const first = this.frames === 0 || repeat;
      if (this.frames === 0) this.wall0 = wallMs;
      const tauW = Math.min(AVG_TAU, Math.max((wallMs - this.wall0) / 1000, dtWall));
      const alpha = first ? 1 : 1 - Math.exp(-dtWall / (tauW / 2));
      const kPeak = first ? 0 : Math.exp(-Math.min(dtWall, 5) / PEAK_TAU), kRef = first ? 0 : Math.exp(-Math.min(dtWall, 5) / REF_TAU);
      this.parts(plan, f, alpha, kPeak, kRef, repeat ? NaN : f.t - this.t);
      this.wall = wallMs;
      fresh = !repeat;
    }
    const dw = Number.isFinite(this.wallW) ? Math.max(0, (wallMs - this.wallW) / 1000) : Infinity;
    this.wires(plan, f, Number.isFinite(dw) ? 1 - Math.exp(-dw / (AVG_TAU / 2)) : 1, Number.isFinite(dw) ? Math.exp(-Math.min(dw, 5) / REF_TAU) : 0);
    this.wallW = wallMs;
    return fresh;
  }

  /** Show one moment of the recording (the paused scope's playhead): the instant figures of that frame stand as the average
   *  too, and what the meter learned about scale (the 30 s peaks, the band and heat references) is kept, so colours and
   *  fill levels stay comparable from moment to moment. */
  pushStill(doc: BscDoc, f: EFrame, over?: LoadOverride): void {
    const wr = this.wireRef, pr = this.partRef, lr = this.lossRef, pk = this.ePeak.slice();
    this.reset();
    this.push(doc, f, 0, over, true);
    this.wireRef = Math.max(this.wireRef, wr); this.partRef = Math.max(this.partRef, pr); this.lossRef = Math.max(this.lossRef, lr);
    if (pk.length === this.ePeak.length) for (let i = 0; i < pk.length; i++) this.ePeak[i] = Math.max(this.ePeak[i], pk[i]);
  }

  /** Feed the frames the engine stored since the last call, oldest first. `tauSim`: the moving average's time constant in simulated
   *  seconds (AVG_TAU of wall time at the timebase in force). Returns how many frames were taken in. */
  pushDense(doc: BscDoc, frames: EFrame[], tauSim: number, over?: LoadOverride): number {
    let n = 0;
    for (const f of frames) {
      const plan = this.prepare(doc, f.netOfPoint, over);
      // (a frame not after the last one is skipped: the display frame can have run ahead of the stored ones, and a restart is the driver's to see)
      if (this.frames > 0 && f.t <= this.t) continue;
      const dt = this.frames === 0 ? Infinity : f.t - this.t;
      const k = (tau: number) => (Number.isFinite(dt) ? Math.exp(-dt / tau) : 0);
      // until a window has passed the average is the plain mean of what there is (a young exponential average is its first frame)
      const tauK = Math.min(tauSim, Math.max(Number.isFinite(this.t0) ? f.t - this.t0 : 0, Number.isFinite(dt) ? dt : 0));
      const alpha = this.frames === 0 || !(tauSim > 0) ? 1 : 1 - k(tauK / 2);
      this.parts(plan, f, alpha, k(tauSim * (PEAK_TAU / AVG_TAU)), k(tauSim * (REF_TAU / AVG_TAU)), Number.isFinite(dt) ? dt : NaN);
      n++;
    }
    return n;
  }

  private vb: Float64Array = new Float64Array(8);
  private vbuf(n: number): Float64Array { if (this.vb.length < n) this.vb = new Float64Array(n); return this.vb; }

  /** One frame of the parts: figures, averages, references, the energy check, the sheet boxes. `dt`: simulated time since the last frame (NaN: none). */
  private parts(plan: Plan, f: EFrame, alpha: number, peakK: number, refK: number, dt: number) {
    if (this.frames === 0 || !Number.isFinite(this.t0)) this.t0 = f.t;
    const nodeV = f.nodeV, nv = nodeV.length;
    let vb = this.vbuf(8);
    let ci = 0, eTotal = 0, pref = 0, lref = 0;
    const n = plan.doc.parts.length;
    for (let k = 0; k < n; k++) {
      const info = plan.info[k];
      if (info.role === 'skip') continue;
      const pn = plan.pinNet[k], pi = f.pinI[k];
      if (!pi || pi.length < pn.length) { this.unreadMask[k] = 1; this.setPart(k, 0, 0, 0, NaN, alpha, peakK, false); continue; }
      this.unreadMask[k] = 0;
      if (pn.length > vb.length) vb = this.vbuf(pn.length);
      for (let j = 0; j < pn.length; j++) { const nn = pn[j]; vb[j] = nn >= 0 && nn < nv ? nodeV[nn] : 0; }
      let p = 0;
      for (let j = 0; j < pn.length; j++) { const a = pi[j]; if (Number.isFinite(a) && Number.isFinite(vb[j])) p += a * vb[j]; }
      const v = vb[0] - (pn.length > 1 ? vb[1] : 0), i0 = Number.isFinite(pi[0]) ? pi[0] : 0;
      const s = splitPower(info, p, v, i0, pn.length > 2 && Number.isFinite(pi[2]) ? pi[2] : 0);
      this.setPart(k, p, s.loss, s.stored, s.energy, alpha, peakK, true);
      if (info.hasEnergy) { ci += s.stored; eTotal += s.energy; }
      const a = Math.abs(this.pA[k]);
      if (a > pref) pref = a;
      const l = Math.abs(info.role === 'cap' || info.role === 'ind' ? this.lossA[k] : info.role === 'loss' ? this.pA[k] : 0);
      if (l > lref) lref = l;
    }
    for (let q = 0; q < plan.flags.length; q++) {
      const fl = plan.flags[q], v = fl.net < nv ? nodeV[fl.net] : 0;
      let i = 0;
      for (const [k, j] of fl.pins) { const c = f.pinI[k]?.[j]; if (Number.isFinite(c)) i += c; }
      for (const b of fl.boxes) { const c = f.pinCur?.get(pkey(b[0], b[1])); if (c !== undefined && Number.isFinite(c)) i += c; }
      this.setPart(n + q, Number.isFinite(v) ? -v * i : 0, 0, 0, NaN, alpha, peakK, true);
      pref = Math.max(pref, Math.abs(this.pA[n + q]));
    }
    for (let m = 0; m < plan.modules.length; m++) {
      const mod = plan.modules[m];
      let p = 0;
      for (let j = 0; j < mod.pts.length; j++) {
        const cur = f.pinCur?.get(pkey(mod.pts[j][0], mod.pts[j][1])), nn = mod.pinNet[j];
        if (cur !== undefined && Number.isFinite(cur) && nn >= 0 && nn < nv) p += cur * nodeV[nn];
      }
      this.mI[m] = p; this.m1[m] += alpha * (p - this.m1[m]); this.mA[m] += alpha * (this.m1[m] - this.mA[m]);
    }
    // sticky references: a new maximum is taken at once, a lower one is approached slowly
    this.partRef = Math.max(pref, this.partRef * refK);
    this.lossRef = Math.max(lref, this.lossRef * refK);
    // energy check: the power into the capacitors and inductors (mid-point of this frame and the last) against the change of their energy
    const mid = Number.isFinite(this.ciPrev) && Number.isFinite(dt) ? 0.5 * (ci + this.ciPrev) : ci;
    this.ciPrev = ci;
    this.ciI = mid; this.ci1 += alpha * (mid - this.ci1); this.ciA += alpha * (this.ci1 - this.ciA);
    if (Number.isFinite(dt) && dt > 0 && Number.isFinite(this.ePrevTotal)) {
      const de = (eTotal - this.ePrevTotal) / dt;
      this.deI = de;
      if (this.haveCheck) { this.de1 += alpha * (de - this.de1); this.deA += alpha * (this.de1 - this.deA); } else this.de1 = this.deA = de;
      this.haveCheck = true;
    }
    this.ePrevTotal = eTotal; this.tPrev = f.t;
    this.t = f.t;
    if (this.frames === 0 || !Number.isNaN(dt)) this.frames++; // a repeat of the last moment is not a new frame
  }

  /** The wires: power along a -> b through each, relative to ground. */
  private wires(plan: Plan, f: EFrame, alpha: number, refK: number) {
    const wi = f.wireI, nw = plan.doc.wires.length, nv = f.nodeV.length;
    let wref = 0;
    if (wi) {
      for (let i = 0; i < nw; i++) {
        const nn = plan.wireA[i], c = wi[i];
        const w = nn >= 0 && nn < nv && Number.isFinite(c) ? f.nodeV[nn] * c : 0;
        this.wI[i] = w; this.w1[i] += alpha * (w - this.w1[i]); this.wA[i] += alpha * (this.w1[i] - this.wA[i]);
        const a = Math.abs(this.wA[i]);
        if (a > wref) wref = a;
      }
    }
    this.wireRef = Math.max(wref, this.wireRef * refK);
  }

  private setPart(k: number, p: number, loss: number, stored: number, energy: number, alpha: number, peakK: number, read: boolean) {
    this.pI[k] = p; this.p1[k] += alpha * (p - this.p1[k]); this.pA[k] += alpha * (this.p1[k] - this.pA[k]);
    this.lossI[k] = loss; this.loss1[k] += alpha * (loss - this.loss1[k]); this.lossA[k] += alpha * (this.loss1[k] - this.lossA[k]);
    this.stI[k] = stored; this.st1[k] += alpha * (stored - this.st1[k]); this.stA[k] += alpha * (this.st1[k] - this.stA[k]);
    if (Number.isFinite(energy)) {
      this.eI[k] = energy; this.e1[k] += alpha * (energy - this.e1[k]); this.eA[k] += alpha * (this.e1[k] - this.eA[k]);
      this.ePeak[k] = Math.max(energy, this.ePeak[k] * peakK);
    } else if (!read) { this.eI[k] = 0; this.e1[k] = 0; this.eA[k] = 0; }
  }

  /** Fill of a capacitor or inductor: its stored energy against its own peak of the last 30 s (0..1), NaN for other parts. */
  fill(k: number, average: boolean): number {
    if (!this.plan?.info[k]?.hasEnergy) return NaN;
    const pk = this.ePeak[k];
    if (!(pk > 0)) return 0;
    return Math.max(0, Math.min(1, (average ? this.eA[k] : this.eI[k]) / pk));
  }

  /** Per-wire power for drawing (W, along a -> b). */
  wirePower(average: boolean): Float64Array { return average ? this.wA : this.wI; }
  partPower(average: boolean): Float64Array { return average ? this.pA : this.pI; }
  /** Switching loss of a loss-model part (W), 0 for every other part. */
  switching(id: string): number { return this.sw.get(id) ?? 0; }
  partLoss(average: boolean): Float64Array { return average ? this.lossA : this.lossI; }

  ledger(average: boolean): Ledger | null {
    const plan = this.plan;
    if (!plan || this.frames === 0) return null;
    const P = average ? this.pA : this.pI, L = average ? this.lossA : this.lossI, S = average ? this.stA : this.stI, E = average ? this.eA : this.eI;
    const rows: LedgerRow[] = [], unread: string[] = [];
    for (let k = 0; k < plan.ids.length; k++) {
      const info = plan.info[k];
      if (info.role === 'skip') continue;
      if (this.unreadMask[k]) { unread.push(plan.ids[k]); continue; }
      const part = plan.doc.parts[k], flag = plan.flags[k - plan.doc.parts.length];
      rows.push({ id: plan.ids[k], type: part?.type ?? 'power', ...(flag ? { pick: flag.pick } : {}), role: info.role, p: P[k], loss: L[k], stored: S[k], energy: info.hasEnergy ? E[k] : null, ...(this.sw.has(plan.ids[k]) ? { sw: this.sw.get(plan.ids[k]) } : {}) });
    }
    const MP = average ? this.mA : this.mI;
    plan.modules.forEach((m, i) => rows.push({ id: m.id, type: 'module', role: 'module', p: MP[i], loss: MP[i], stored: 0, energy: null }));
    const ci = average ? this.ciA : this.ciI, de = average ? this.deA : this.deI;
    let check: Ledger['check'] = null;
    if (this.haveCheck) {
      const diff = de - ci, scale = Math.max(Math.abs(ci), Math.abs(de));
      check = { storedPower: ci, dEdt: de, diff, rel: scale > 0 ? Math.abs(diff) / scale : 0 };
    }
    return sumLedger(rows, this.t, average ? 'average' : 'instant', check, unread);
  }
}
