// Named measurements with pass/fail limits: pure, so a plain node test can load it. A twin of crates/bs-engine/src/measure.rs
// (the headless MCP tools and the tests there): both follow docs/USER_GUIDE.md "Measurements" and are tested on the same
// synthetic waveforms, so a number means the same in the window and in the CLI.
import { eng, parseEng } from '../../shell/format';
import { highTime } from '../scope/trace-stats';

/** One measurement as saved in the circuit (`measurements` in the .bsc). */
export interface MeasureDef {
  name: string;
  /** min max mean rms pp final value at freq duty rise fall overshoot settling ripple delay efficiency loss, and for an AC
   *  result gain phase bw3db ugf phase_margin gain_margin */
  kind: string;
  /** a series name, for `efficiency` the output power expression, for `loss` a part id (empty: every part) */
  signal?: string;
  /** `delay` target, or the input power expression of `efficiency` */
  signal2?: string;
  from?: number; to?: number;
  /** `at`: the x position (time); `gain` / `phase`: the frequency */
  at?: number;
  /** `settling`: the band as a fraction of the step (default 0.02) */
  band?: number;
  /** `rise` / `fall`: lower and upper thresholds as fractions of the step (default 0.1 and 0.9) */
  low?: number; high?: number;
  /** `delay`: the level as a fraction of each swing (default 0.5); `bw3db`: the reference gain in dB */
  level?: number;
  /** `delay`: `rise` (default) or `fall` */
  edge?: string;
  /** `thd` / `thdn`: the fundamental in hertz (absent: `fund`, else the run's own repeating frequency) */
  f0?: number;
  /** `thd` / `thdn` without `f0`: a frequency in hertz, `auto`, or the name of a signal whose frequency is the fundamental */
  fund?: string | number;
  /** `thd`: the highest harmonic summed, 2..N (default 9, at most 50) */
  harmonics?: number;
  /** `thd` / `thdn`: whole periods at the end of the run (default 1) */
  periods?: number;
  /** `thd` / `thdn`: seconds from the start of the run the window must start at or after */
  settle?: number;
  /** `thd` / `thdn`: `%` (default) or `dB` (20 log10 of the fraction; limits in the same unit) */
  unit?: string;
  /** `thdn`: the top of the noise band in hertz (absent: the whole window) */
  bw?: number;
  /** `thdn`: the bottom of the noise band in hertz (default 0; DC never counts) */
  high_pass?: number;
  min?: number; max?: number;
}

export interface MeasureResult {
  name: string; kind: string;
  value: number | null;
  unit: string;
  /** true PASS, false FAIL, null no limits */
  pass: boolean | null;
  min?: number; max?: number;
  note?: string;
  /** `at` on an AC sweep: the phase in degrees there (the value is the gain in dB) */
  phase?: number;
}

export interface Sig { name: string; unit: string; values: ArrayLike<number> }

/** The PASS / FAIL badge of the Measurements header: null with no data to judge (a result with its own view) or no
 *  limits, else FAIL when any judged row fails. */
export function badgeOf(runs: { pass: boolean | null }[][], anyLimit: boolean): 'pass' | 'fail' | null {
  if (!runs.length || !anyLimit) return null;
  return runs.every(r => r.every(m => m.pass !== false)) ? 'pass' : 'fail';
}
export interface AcSig { name: string; magDb: ArrayLike<number>; phaseDeg: ArrayLike<number> }
export type MData =
  | { kind: 'time'; x: ArrayLike<number>; series: Sig[]; sweep?: boolean;
    /** every signal the run kept, where `series` holds the probes only (the loss kind reads the parts' energies) */
    all?: Sig[]; /** the time axis of `all` when it is a thinned copy */ allX?: ArrayLike<number> }
  | { kind: 'ac'; f: ArrayLike<number>; series: AcSig[] }
  | { kind: 'op'; rows: { name: string; value: number; unit: string }[] };

/** Every kind: its label, what it reads and which of the optional fields it uses (the editor shows only those). */
export interface KindInfo { kind: string; label: string; data: 'time' | 'ac'; fields: ('signal' | 'signal2' | 'from' | 'to' | 'at' | 'band' | 'low' | 'high' | 'level' | 'edge' | 'f0' | 'harmonics' | 'periods' | 'settle' | 'unit' | 'bw' | 'high_pass')[]; help: string }
export const KINDS: KindInfo[] = [
  { kind: 'min', label: 'Minimum', data: 'time', fields: ['signal', 'from', 'to'], help: 'Lowest value in the window.' },
  { kind: 'max', label: 'Maximum', data: 'time', fields: ['signal', 'from', 'to'], help: 'Highest value in the window.' },
  { kind: 'mean', label: 'Average', data: 'time', fields: ['signal', 'from', 'to'], help: 'Time-weighted average in the window.' },
  { kind: 'rms', label: 'RMS', data: 'time', fields: ['signal', 'from', 'to'], help: 'Time-weighted root mean square in the window.' },
  { kind: 'pp', label: 'Peak to peak', data: 'time', fields: ['signal', 'from', 'to'], help: 'Highest minus lowest value in the window.' },
  { kind: 'final', label: 'Final value', data: 'time', fields: ['signal', 'from', 'to'], help: 'The last value in the window.' },
  { kind: 'at', label: 'Value at', data: 'time', fields: ['signal', 'at'], help: 'The value at one time or swept value.' },
  { kind: 'freq', label: 'Frequency', data: 'time', fields: ['signal', 'from', 'to'], help: 'Repetition rate from the rising edges through the middle level.' },
  { kind: 'duty', label: 'Duty cycle', data: 'time', fields: ['signal', 'from', 'to'], help: 'Percent of each period spent above the middle level.' },
  { kind: 'rise', label: 'Rise time', data: 'time', fields: ['signal', 'from', 'to', 'low', 'high'], help: 'Time from the lower to the upper threshold on the first rising edge. Default: 10 % to 90 %.' },
  { kind: 'fall', label: 'Fall time', data: 'time', fields: ['signal', 'from', 'to', 'low', 'high'], help: 'Time between the upper and lower threshold on the first falling edge.' },
  { kind: 'overshoot', label: 'Overshoot', data: 'time', fields: ['signal', 'from', 'to'], help: 'Percent the output goes past its final value after a step. The window should hold one step.' },
  { kind: 'settling', label: 'Settling time', data: 'time', fields: ['signal', 'from', 'to', 'band'], help: 'Time until the output stays within the band of its final value. Default band: 2 % of the step.' },
  { kind: 'ripple', label: 'Ripple', data: 'time', fields: ['signal', 'from', 'to'], help: 'Peak to peak after a start time. Set From to skip the start-up.' },
  { kind: 'delay', label: 'Delay between signals', data: 'time', fields: ['signal', 'signal2', 'from', 'to', 'level', 'edge'], help: 'Time from the first signal crossing its middle level to the second signal crossing it.' },
  { kind: 'thd', label: 'THD', data: 'time', fields: ['signal', 'f0', 'harmonics', 'periods', 'settle', 'unit'], help: 'Harmonics 2 to N against the fundamental, over the last whole periods. Empty fundamental: the run frequency.' },
  { kind: 'thdn', label: 'THD+N', data: 'time', fields: ['signal', 'f0', 'periods', 'settle', 'bw', 'high_pass', 'unit'], help: 'Everything above DC but the fundamental, against the fundamental.' },
  { kind: 'efficiency', label: 'Efficiency', data: 'time', fields: ['signal', 'signal2', 'from', 'to'], help: 'Average output power over average input power, in percent. Signal: output power, such as V(OUT)*I(RL). Signal 2: input power.' },
  { kind: 'loss', label: 'Loss', data: 'time', fields: ['signal', 'from', 'to'], help: 'Average loss of a part with a loss model. Empty: all of them.' },
  { kind: 'gain', label: 'Gain at frequency', data: 'ac', fields: ['signal', 'at'], help: 'Gain in dB at one frequency.' },
  { kind: 'phase', label: 'Phase at frequency', data: 'ac', fields: ['signal', 'at'], help: 'Phase in degrees at one frequency.' },
  { kind: 'bw3db', label: '-3 dB frequency', data: 'ac', fields: ['signal', 'level'], help: 'First frequency where the gain is 3 dB below its first value or the Level reference.' },
  { kind: 'ugf', label: 'Unity-gain frequency', data: 'ac', fields: ['signal'], help: 'First frequency where the gain falls through 0 dB.' },
  { kind: 'phase_margin', label: 'Phase margin', data: 'ac', fields: ['signal'], help: 'For a loop gain: 180 degrees plus the phase at the unity-gain frequency.' },
  { kind: 'gain_margin', label: 'Gain margin', data: 'ac', fields: ['signal'], help: 'For a loop gain: minus the gain, in dB, where the phase reaches -180 degrees.' },
];
const KIND_DATA = new Map(KINDS.map(k => [k.kind, k.data]));

const unitOfKind = (kind: string): string => {
  switch (kind) {
    case 'freq': case 'bw3db': case 'ugf': return 'Hz';
    case 'duty': case 'overshoot': case 'efficiency': return '%';
    case 'loss': return 'W';
    case 'rise': case 'fall': case 'settling': case 'delay': return 's';
    case 'gain': case 'gain_margin': return 'dB';
    case 'phase': case 'phase_margin': return 'deg';
    case 'thd': case 'thdn': return '%';
    default: return '';
  }
};

/** PASS / FAIL against the limits; null when there are none. A limit on a value that does not exist fails. */
export function verdict(value: number | null, min?: number, max?: number): boolean | null {
  const hasMin = typeof min === 'number' && isFinite(min), hasMax = typeof max === 'number' && isFinite(max);
  if (!hasMin && !hasMax) return null;
  if (value === null || !isFinite(value)) return false;
  return (!hasMin || value >= min!) && (!hasMax || value <= max!);
}

class Fail extends Error {}

function noSignal(name: string | undefined, names: string[]): string {
  if (!name || !name.trim()) return 'Pick a signal.';
  const have = names.slice(0, 6);
  return `There is no signal "${name.trim()}" in this result${have.length ? ` (it has ${have.join(', ')})` : ''}.`;
}

/** Another name of a signal: a probe's own name ("Output ripple") -> the probe's automatic one ("V OUT"), which names its
 *  series in a result (set by the Analysis view from the circuit's probes: engine/probeName.ts). */
let signalAlias: ((name: string) => string | undefined) | null = null;
export function setSignalAlias(f: ((name: string) => string | undefined) | null) { signalAlias = f; }

/** Case-insensitive lookup. A bare net name ("OUT") also finds "V(OUT)"; a probe's own name finds the probe's series. */
function find<T extends { name: string }>(list: T[], name: string | undefined): T | undefined {
  const n = (name ?? '').trim().toLowerCase();
  if (!n) return undefined;
  // V(OUT) as the CLI and the files write it is the probe "V OUT" the window plots (I(R1): "I R1")
  const probe = n.replace(/^([vi])\((.+)\)$/, '$1 $2');
  const hit = list.find(s => s.name.toLowerCase() === n) ?? list.find(s => s.name.toLowerCase() === `v(${n})`) ?? (probe !== n ? list.find(s => s.name.toLowerCase() === probe) : undefined);
  if (hit || !signalAlias) return hit;
  const a = signalAlias((name ?? '').trim());
  return a ? list.find(s => s.name === a) ?? list.find(s => s.name.toLowerCase() === a.toLowerCase()) : undefined;
}

/** Evaluate one definition. Never throws: a missing signal or an unmeasurable shape gives value null and a note. */
export function evalMeasure(m: MeasureDef, d: MData): MeasureResult {
  const isAcKind = KIND_DATA.get(m.kind) === 'ac';
  let unit = isFourierKind(m.kind) ? (/^db$/i.test(m.unit ?? '') ? 'dB' : '%') : unitOfKind(m.kind);
  let value: number | null = null, note: string | undefined, phase: number | undefined;
  try {
    let v: number;
    if (d.kind === 'ac' && m.kind === 'at') {
      // `at` on an AC sweep: the gain in dB at the frequency, with the phase (bs-engine measure.rs alike)
      unit = 'dB';
      v = acValue({ ...m, kind: 'gain' }, d);
      try { const p = acValue({ ...m, kind: 'phase' }, d); if (isFinite(p)) phase = p; } catch { /* the gain's note says why */ }
    } else if (d.kind === 'ac') {
      if (!isAcKind) throw new Fail(`${m.kind} needs a transient, DC or operating-point result, not an AC sweep.`);
      v = acValue(m, d);
    } else {
      if (isAcKind) throw new Fail(`${m.kind} needs an AC sweep result.`);
      const sigs: Sig[] = d.kind === 'time' ? d.series : d.rows.map(r => ({ name: r.name, unit: r.unit, values: [r.value] }));
      if (!unit) unit = find(sigs, m.signal)?.unit ?? '';
      v = d.kind === 'time' && m.kind === 'loss' ? partLoss(m, d.all && d.allX ? d.allX : d.x, d.all ?? sigs, d.sweep) : d.kind === 'time' ? timeValue(m, d.x, sigs, d.sweep) : opValue(m, sigs);
    }
    if (isFinite(v)) value = v; else note = 'The value is not a finite number.';
  } catch (e) {
    if (!(e instanceof Fail)) throw e;
    note = e.message;
  }
  return { name: m.name, kind: m.kind, value, unit, pass: verdict(value, m.min, m.max), ...(m.min !== undefined ? { min: m.min } : {}), ...(m.max !== undefined ? { max: m.max } : {}), ...(note ? { note } : {}), ...(value !== null && phase !== undefined ? { phase } : {}) };
}

export const evalAll = (defs: MeasureDef[], d: MData): MeasureResult[] => defs.map(m => evalMeasure(m, d));

/** The agent tools' allPass: no row fails and every row has a value (one that could not be measured is no pass). Twin of
 *  bs-cli tol_cmd.rs `evaluate`. */
export const allPassOf = (rs: MeasureResult[]): boolean => rs.every(r => r.pass !== false && r.value !== null);

function opValue(m: MeasureDef, sigs: Sig[]): number {
  switch (m.kind) {
    case 'value': case 'final': case 'min': case 'max': case 'mean': case 'at': {
      const s = find(sigs, m.signal); if (!s) throw new Fail(noSignal(m.signal, sigs.map(x => x.name)));
      return s.values[0];
    }
    case 'rms': { const s = find(sigs, m.signal); if (!s) throw new Fail(noSignal(m.signal, sigs.map(x => x.name))); return Math.abs(s.values[0]); }
    case 'pp': return 0;
    case 'efficiency': {
      const p = exprSeries(m.signal, sigs, 2, true), q = exprSeries(m.signal2, sigs, 2, true);
      return ratioPct(p[0], q[0]);
    }
    default: throw new Fail(`${m.kind} needs a transient result. An operating point has no waveform.`);
  }
}

function ratioPct(out: number, inp: number): number {
  if (Math.abs(inp) < 1e-30) throw new Fail('The input power is zero.');
  return 100 * out / inp;
}

function windowOf(x: ArrayLike<number>, y: ArrayLike<number>, from?: number, to?: number): [number[], number[]] {
  const n = Math.min(x.length, y.length);
  const lo = from ?? -Infinity, hi = to ?? Infinity;
  const eps = (v: number) => 1e-12 * Math.max(Math.abs(v), 1e-30);
  const ox: number[] = [], oy: number[] = [];
  for (let i = 0; i < n; i++) if (x[i] >= lo - eps(lo) && x[i] <= hi + eps(hi) && isFinite(y[i])) { ox.push(x[i]); oy.push(y[i]); }
  return [ox, oy];
}

/** The samples of [from, to] plus the two window ends themselves, linearly interpolated, when from or to falls between two
 *  samples: the time-weighted kinds (mean, rms, efficiency) integrate over the whole window, not only between the first and
 *  last sample inside it. An end on a sample, or outside the data, adds nothing, so a whole-run value is unchanged. Mirrors
 *  `window_ends` in crates/bs-engine/src/measure.rs. */
function windowEnds(x: ArrayLike<number>, y: ArrayLike<number>, from?: number, to?: number): [number[], number[]] {
  const [ox, oy] = windowOf(x, y, from, to);
  const n = Math.min(x.length, y.length);
  if (n < 2) return [ox, oy];
  if (from !== undefined && to !== undefined && !(from < to)) return [ox, oy];
  const eps = (v: number) => 1e-12 * Math.max(Math.abs(v), 1e-30);
  const inner = (at: number): number | null => {
    if (!isFinite(at) || at <= x[0] || at >= x[n - 1]) return null;
    let lo = 0, hi = n - 1;
    while (hi - lo > 1) { const mid = (lo + hi) >> 1; if (x[mid] <= at) lo = mid; else hi = mid; }
    const x0 = x[lo], x1 = x[hi];
    if (at - x0 <= eps(at) || x1 - at <= eps(at) || !(x1 > x0) || !isFinite(y[lo]) || !isFinite(y[hi])) return null;
    return y[lo] + (y[hi] - y[lo]) * (at - x0) / (x1 - x0);
  };
  if (from !== undefined) { const v = inner(from); if (v !== null) { ox.unshift(from); oy.unshift(v); } }
  if (to !== undefined) { const v = inner(to); if (v !== null) { ox.push(to); oy.push(v); } }
  return [ox, oy];
}

/** Throws when `at` lies outside the data `x` (ascending): `interp` holds the ends, which is right for drawing but wrong for a
 *  measurement (a gain "at 1 MHz" read from a sweep that stops at 10 kHz would be the gain at 10 kHz). */
function within(x: ArrayLike<number>, at: number, what: string, unit: string): void {
  const n = x.length;
  if (!n) return;
  const a = x[0], b = x[n - 1], eps = 1e-9 * Math.max(Math.abs(b - a), Math.abs(a), Math.abs(b));
  if (at < a - eps || at > b + eps) {
    const e = (v: number) => eng(v, unit).replace(/[⁠ ]+/g, ' ').trim();
    throw new Fail(`The ${what} ${e(at)} is outside the result, which covers ${e(a)} to ${e(b)}.`);
  }
}

/** Value at `at` by linear interpolation (the ends hold). */
export function interp(x: ArrayLike<number>, y: ArrayLike<number>, at: number): number {
  const n = Math.min(x.length, y.length);
  if (!n || !isFinite(at)) return NaN;
  if (at <= x[0]) return y[0];
  if (at >= x[n - 1]) return y[n - 1];
  let lo = 0, hi = n - 1;
  while (hi - lo > 1) { const mid = (lo + hi) >> 1; if (x[mid] <= at) lo = mid; else hi = mid; }
  const k = Math.max(1, hi), x0 = x[k - 1], x1 = x[k];
  return x1 > x0 ? y[k - 1] + (y[k] - y[k - 1]) * (at - x0) / (x1 - x0) : y[k];
}

function meanRms(x: number[], y: number[]): [number, number] {
  const n = y.length;
  if (!n) return [NaN, NaN];
  let span = 0, ws = 0, wq = 0;
  for (let k = 1; k < n; k++) {
    const dt = x[k] - x[k - 1];
    if (dt > 0) { span += dt; ws += dt * (y[k] + y[k - 1]) / 2; wq += dt * (y[k] * y[k] + y[k - 1] * y[k - 1]) / 2; }
  }
  if (span > 0) return [ws / span, Math.sqrt(wq / span)];
  let s = 0, q = 0; for (const v of y) { s += v; q += v * v; }
  return [s / n, Math.sqrt(q / n)];
}

const minMax = (y: ArrayLike<number>): [number, number] => {
  let a = Infinity, b = -Infinity;
  for (let i = 0; i < y.length; i++) { if (y[i] < a) a = y[i]; if (y[i] > b) b = y[i]; }
  return [a, b];
};

/** Time of the first crossing of `level` in the direction, at or after index `from`, interpolated; null when none. */
function cross(x: ArrayLike<number>, y: ArrayLike<number>, level: number, rising: boolean, from: number): [number, number] | null {
  for (let k = Math.max(from, 1); k < y.length; k++) {
    const a = y[k - 1], b = y[k];
    if (rising ? (a < level && b >= level) : (a > level && b <= level)) {
      const f = b !== a ? (level - a) / (b - a) : 0;
      return [x[k - 1] + f * (x[k] - x[k - 1]), k];
    }
  }
  return null;
}

/** The two levels a step is measured between: the first and last value when the window holds one clean transition (they
 *  differ by at least half the swing), else the minimum and maximum (a pulse train). */
function stepLevels(y: number[]): [number, number, boolean] {
  const [mn, mx] = minMax(y);
  const ini = y[0], fin = y[y.length - 1];
  return Math.abs(fin - ini) >= 0.5 * (mx - mn) && mx - mn > 0 ? [ini, fin, true] : [mn, mx, false];
}

/** Frequency (Hz) and duty (0..1) of a repeating signal: rising crossings of the middle level with 10 % hysteresis. */
export function freqDuty(x: number[], y: number[]): [number, number] {
  const [mn, mx] = minMax(y);
  const mid = (mn + mx) / 2, pp = mx - mn;
  if (!(pp > 1e-12 && pp > 1e-3 * Math.max(Math.abs(mn), Math.abs(mx)))) return [NaN, NaN];
  const lo = mid - 0.1 * pp;
  const rises: number[] = [];
  let armed = false;
  for (let k = 1; k < y.length; k++) {
    if (y[k - 1] < lo) armed = true;
    if (armed && y[k - 1] < mid && y[k] >= mid) { rises.push(x[k - 1] + (x[k] - x[k - 1]) * (mid - y[k - 1]) / (y[k] - y[k - 1])); armed = false; }
    if (y[k] < lo) armed = true;
  }
  if (rises.length < 2) return [NaN, NaN];
  const span = rises[rises.length - 1] - rises[0];
  let hi = 0;
  for (let k = 1; k < y.length; k++) hi += highTime(x[k - 1], x[k], y[k - 1], y[k], mid, rises[0], rises[rises.length - 1]);
  return [(rises.length - 1) / span, span > 0 ? hi / span : NaN];
}

/** Average loss of a loss-model part (W), or of all of them for an empty `signal`: what its conduction and switching
 *  energies gained over the window, by its length (measure.rs part_loss). */
function partLoss(m: MeasureDef, t: ArrayLike<number>, sigs: Sig[], sweep = false): number {
  if (sweep) throw new Fail('loss needs a transient result, not a DC sweep.');
  const id = (m.signal ?? '').trim();
  let any = false, sum = 0;
  for (const s of sigs) {
    const k = /^@(.+)\[(e_cond|e_sw)\]$/.exec(s.name.trim());
    if (!k || (id && k[1].toLowerCase() !== id.toLowerCase())) continue;
    const [x, y] = windowEnds(t, s.values, m.from, m.to);
    if (!x.length) throw new Fail('The window holds no points.');
    if (!(x[x.length - 1] > x[0])) throw new Fail('The window holds fewer than two points.');
    any = true;
    sum += (y[y.length - 1] - y[0]) / (x[x.length - 1] - x[0]);
  }
  if (!any) throw new Fail(id ? `${id} has no losses in this result. Turn on its loss model.` : 'No part of this result has losses. Turn on a loss model.');
  return sum;
}

function timeValue(m: MeasureDef, t: ArrayLike<number>, sigs: Sig[], sweep = false): number {
  const kind = m.kind;
  if (kind === 'efficiency') {
    const p = exprSeries(m.signal, sigs, t.length, false), q = exprSeries(m.signal2, sigs, t.length, false);
    const [tx, py] = windowEnds(t, p, m.from, m.to), [, qy] = windowEnds(t, q, m.from, m.to);
    if (py.length < 2 || py.length !== qy.length) throw new Fail('The window holds fewer than two points.');
    return ratioPct(meanRms(tx, py)[0], meanRms(tx, qy)[0]);
  }
  const s = find(sigs, m.signal);
  if (!s) throw new Fail(noSignal(m.signal, sigs.map(x => x.name)));
  if (kind === 'at' || kind === 'value') {
    if (m.at === undefined) throw new Fail('Give the time.');
    within(t, m.at, 'position', '');
    return interp(t, s.values, m.at);
  }
  if (isFourierKind(kind)) {
    // a DC sweep's x is a source value, not time
    if (sweep) throw new Fail(`${kind} needs a transient result, not a DC sweep.`);
    return distortion(m, t, s.values, sigs);
  }
  const [x, y] = windowOf(t, s.values, m.from, m.to);
  if (!y.length) throw new Fail('The window holds no points.');
  const [mn, mx] = minMax(y);
  switch (kind) {
    case 'min': return mn;
    case 'max': return mx;
    case 'pp': case 'ripple': return mx - mn;
    case 'final': return y[y.length - 1];
    case 'mean': case 'rms': {
      const [xe, ye] = windowEnds(t, s.values, m.from, m.to);
      return meanRms(xe, ye)[kind === 'mean' ? 0 : 1];
    }
    case 'freq': case 'duty': {
      const [f, dty] = freqDuty(x, y);
      const v = kind === 'freq' ? f : dty * 100;
      if (!isFinite(v)) throw new Fail('No repeating edges in the window.');
      return v;
    }
    case 'rise': case 'fall': {
      if (y.length < 2) throw new Fail('The window holds fewer than two points.');
      const [a, b] = stepLevels(y);
      const rising = kind === 'rise';
      const [start, end] = rising ? [Math.min(a, b), Math.max(a, b)] : [Math.max(a, b), Math.min(a, b)];
      if (Math.abs(end - start) < 1e-30) throw new Fail('The signal does not move.');
      const lf = m.low ?? 0.1, hf = m.high ?? 0.9;
      if (!(0 <= lf && lf < hf && hf <= 1)) throw new Fail('Thresholds must satisfy 0 <= low < high <= 1.');
      const c1 = cross(x, y, start + lf * (end - start), rising, 1);
      if (!c1) throw new Fail('The signal never crosses the lower threshold.');
      const c2 = cross(x, y, start + hf * (end - start), rising, c1[1]);
      if (!c2) throw new Fail('The signal never reaches the upper threshold.');
      return c2[0] - c1[0];
    }
    case 'overshoot': case 'settling': {
      if (y.length < 2) throw new Fail('The window holds fewer than two points.');
      const [ini, fin, clean] = stepLevels(y);
      if (!clean) throw new Fail('No single step in the window. Start it before the edge, end it after the output settles.');
      if (kind === 'overshoot') {
        const step = fin - ini, peak = step > 0 ? mx - fin : fin - mn;
        return 100 * Math.max(peak, 0) / Math.abs(step);
      }
      const band = Math.abs(m.band ?? 0.02) * Math.abs(fin - ini);
      let lastOut = -1;
      for (let k = 0; k < y.length; k++) if (Math.abs(y[k] - fin) > band) lastOut = k;
      if (lastOut < 0) return 0;
      if (lastOut + 1 >= y.length) throw new Fail('The signal is still outside the band at the end of the window.');
      const a = Math.abs(y[lastOut] - fin), b = Math.abs(y[lastOut + 1] - fin);
      const f = Math.abs(a - b) > 0 ? (a - band) / (a - b) : 1;
      return x[lastOut] + Math.min(1, Math.max(0, f)) * (x[lastOut + 1] - x[lastOut]) - x[0];
    }
    case 'delay': {
      const s2 = find(sigs, m.signal2);
      if (!s2) throw new Fail(noSignal(m.signal2, sigs.map(z => z.name)));
      const [xa, ya] = windowOf(t, s.values, m.from, m.to), [xb, yb] = windowOf(t, s2.values, m.from, m.to);
      if (ya.length < 2 || yb.length < 2) throw new Fail('The window holds fewer than two points.');
      const rising = !((m.edge ?? '').toLowerCase() === 'fall');
      const f = m.level ?? 0.5;
      const at = (xx: number[], yy: number[]) => { const [a, b] = minMax(yy); return cross(xx, yy, a + f * (b - a), rising, 1)?.[0] ?? null; };
      const ta = at(xa, ya); if (ta === null) throw new Fail('The first signal has no such edge in the window.');
      const tb = at(xb, yb); if (tb === null) throw new Fail('The second signal has no such edge in the window.');
      return tb - ta;
    }
    default: throw new Fail(`Unknown measurement kind "${kind}".`);
  }
}

// ---------------------------------------------------------------------------------------------------- AC

/** Phase with the +-180 wraps removed, so a loop's phase keeps falling past -180. */
export function unwrapPhase(p: ArrayLike<number>): number[] {
  const out: number[] = [];
  let off = 0;
  for (let k = 0; k < p.length; k++) {
    if (k > 0) {
      const d = p[k] - p[k - 1];
      if (d > 180) off -= 360 * Math.floor((d + 180) / 360);
      else if (d < -180) off += 360 * Math.floor((-d + 180) / 360);
    }
    out.push(p[k] + off);
  }
  return out;
}

function acValue(m: MeasureDef, a: Extract<MData, { kind: 'ac' }>): number {
  const s = find(a.series, m.signal);
  if (!s) throw new Fail(noSignal(m.signal, a.series.map(z => z.name)).replace('in this result', 'in this AC result'));
  const f = a.f;
  if (f.length < 2 || s.magDb.length !== f.length) throw new Fail('The AC result is empty.');
  const lf = Array.from(f, v => Math.log10(Math.max(v, 1e-30)));
  const atF = (ys: ArrayLike<number>, hz: number) => interp(lf, ys, Math.log10(Math.max(hz, 1e-30)));
  const phase = unwrapPhase(s.phaseDeg);
  const mag = s.magDb;
  switch (m.kind) {
    case 'gain': if (m.at === undefined) throw new Fail('Give the frequency.'); within(f, m.at, 'frequency', 'Hz'); return atF(mag, m.at);
    case 'phase': if (m.at === undefined) throw new Fail('Give the frequency.'); within(f, m.at, 'frequency', 'Hz'); return atF(phase, m.at);
    case 'bw3db': {
      const c = cross(lf, mag, (m.level ?? mag[0]) - 3.0103, false, 1);
      if (!c) throw new Fail('The gain never falls 3 dB below its reference in the sweep.');
      return Math.pow(10, c[0]);
    }
    case 'ugf': {
      const c = cross(lf, mag, 0, false, 1);
      if (!c) throw new Fail('The gain never crosses 0 dB downward in the sweep.');
      return Math.pow(10, c[0]);
    }
    case 'phase_margin': case 'gain_margin': {
      // A loop gain measured as an inverting transfer starts 180 degrees away from the loop's own phase (0, -90 or -180 at
      // low frequency): +-180 is an inverting loop of type 0 and +90 an inverting integrator, while -90 is an
      // integrator that is not inverted. Turn the first kind to start in (-135, 45].
      const turns = 360 * Math.round(phase[0] / 360), q = phase[0] - turns;
      const off = turns + (q > 45 ? 180 : q < -135 ? -180 : 0);
      const adj = phase.map(p => p - off);
      if (m.kind === 'phase_margin') {
        const u = cross(lf, mag, 0, false, 1);
        if (!u) throw new Fail('The loop gain never crosses 0 dB downward in the sweep.');
        return 180 + interp(lf, adj, u[0]);
      }
      const g = gainMarginOf(lf, mag, adj);
      if (g === null) throw new Fail('The loop phase never reaches -180 degrees in the sweep.');
      return g;
    }
    default: throw new Fail(`Unknown measurement kind "${m.kind}".`);
  }
}

/** The gain margin as MATLAB and python-control margin() give it (one rule with the loop-gain view and the report, HX2-11):
 *  of every point where the loop phase `adj` (degrees, unwrapped) passes -180 + 360 k in either direction, minus the gain
 *  there, the one nearest 0 dB (on a tie the lowest frequency). Twin of `gain_margin_of` in crates/bs-engine/src/measure.rs. */
export function gainMarginOf(lf: ArrayLike<number>, mag: ArrayLike<number>, adj: ArrayLike<number>): number | null {
  const n = Math.min(lf.length, mag.length, adj.length);
  let best: number | null = null;
  for (let k = 1; k < n; k++) {
    const a = adj[k - 1], b = adj[k];
    if (!(isFinite(a) && isFinite(b) && isFinite(mag[k - 1]) && isFinite(mag[k])) || mag[k - 1] < -250 || mag[k] < -250) continue;
    const k0 = Math.floor((a + 180) / 360), k1 = Math.floor((b + 180) / 360);
    if (k0 === k1) continue;
    const target = 360 * Math.max(k0, k1) - 180, t = b !== a ? (target - a) / (b - a) : 0;
    const gm = -(mag[k - 1] + t * (mag[k] - mag[k - 1]));
    if (best === null || Math.abs(gm) < Math.abs(best)) best = gm;
  }
  return best;
}

// ---------------------------------------------------------------------------------------------------- expressions

type Val = number | number[];
const zip = (a: Val, b: Val, f: (x: number, y: number) => number): Val => {
  if (typeof a === 'number') return typeof b === 'number' ? f(a, b) : b.map(v => f(a, v));
  return typeof b === 'number' ? a.map(v => f(v, b)) : a.map((v, i) => f(v, b[i]));
};

/** Evaluate a signal expression ("V(OUT)*I(RL)", "-V(IN)*I(V1)") sample by sample: + - * / and brackets, numbers, V(name) / I(name)
 *  and "quoted series names". With `scalar` the signals hold one value (an operating point). */
function exprSeries(src: string | undefined, sigs: Sig[], n: number, scalar: boolean): number[] {
  if (!src || !src.trim()) throw new Fail('Give the power expression, for example V(OUT)*I(RL).');
  const b = Array.from(src);
  let i = 0;
  const ws = () => { while (i < b.length && /\s/.test(b[i])) i++; };
  const lookup = (name: string): Val => {
    const s = find(sigs, name);
    if (!s) throw new Fail(noSignal(name, sigs.map(z => z.name)));
    if (scalar) return s.values[0];
    if (s.values.length !== n) throw new Fail(`The signal "${name}" has a different number of points.`);
    return Array.from(s.values);
  };
  const atom = (): Val => {
    ws();
    const c = b[i];
    if (c === undefined) throw new Fail('The expression ends early.');
    if (c === '(') { i++; const v = expr(); ws(); if (b[i] !== ')') throw new Fail('Missing a closing bracket.'); i++; return v; }
    if (c === '"') { const e = b.indexOf('"', i + 1); if (e < 0) throw new Fail('Missing a closing quote.'); const name = b.slice(i + 1, e).join(''); i = e + 1; return lookup(name); }
    if (/[0-9.]/.test(c)) {
      const s = i;
      while (i < b.length && (/[0-9.]/.test(b[i]) || (/[eE]/.test(b[i]) && /[0-9+-]/.test(b[i + 1] ?? '')) || (/[+-]/.test(b[i]) && /[eE]/.test(b[i - 1])))) i++;
      const t = b.slice(s, i).join(''), v = Number(t);
      if (!isFinite(v)) throw new Fail(`"${t}" is not a number.`);
      return v;
    }
    if (/[A-Za-z]/.test(c)) {
      const s = i;
      while (i < b.length && /[A-Za-z0-9_]/.test(b[i])) i++;
      if (b[i] === '(') { const e = b.indexOf(')', i); if (e < 0) throw new Fail('Missing a closing bracket.'); const name = b.slice(s, e + 1).join(''); i = e + 1; return lookup(name); }
      return lookup(b.slice(s, i).join(''));
    }
    throw new Fail(`Unexpected "${c}" in the expression.`);
  };
  const unary = (): Val => { ws(); if (b[i] === '-') { i++; return zip(0, unary(), (x, y) => x - y); } return atom(); };
  const term = (): Val => { let v = unary(); for (;;) { ws(); if (b[i] === '*') { i++; v = zip(v, unary(), (x, y) => x * y); } else if (b[i] === '/') { i++; v = zip(v, unary(), (x, y) => x / y); } else return v; } };
  const expr = (): Val => { let v = term(); for (;;) { ws(); if (b[i] === '+') { i++; v = zip(v, term(), (x, y) => x + y); } else if (b[i] === '-') { i++; v = zip(v, term(), (x, y) => x - y); } else return v; } };
  const v = expr();
  ws();
  if (i < b.length) throw new Fail(`Unexpected "${b.slice(i).join('')}" in the expression.`);
  return typeof v === 'number' ? new Array(n).fill(v) : v;
}

/** `thd` and `thdn` (also written `thd+n`): the period-locked Fourier measurement. */
export const isFourierKind = (kind: string) => kind === 'thd' || kind === 'thdn' || kind === 'thd+n' || kind === 'thd_n';

/** The engine's one Fourier core (the WASM `fourier` export, bs_engine::fourier::four), set once the engine is loaded, so
 *  the window and the CLI give the same THD. Its result is `{ f0, harmonics: [{ n, freq, mag, ... }], thd, dc, rms }`. */
export type FourierFn = (t: Float64Array, y: Float64Array, f0: number, harmonics?: number, grid?: number, periods?: number, settle?: number) => any;
let fourierFn: FourierFn | null = null;
let fourierWhy = 'The Fourier core is still loading.';
/** Set the core (null with a reason when the engine could not load: the rows then say why). */
export function setFourier(f: FourierFn | null, why?: string) { fourierFn = f; fourierWhy = why ?? 'The Fourier core is still loading.'; }

/** One harmonic of the Fourier result and the THD / THD+N fractions: what the THD view shows beside the value. */
export interface FourierDetail { f0: number; from: number; to: number; band: [number, number] | null; harmonics: { n: number; freq: number; mag: number; normMag: number }[]; thd: number; thdn: number }

/** The fundamental of a THD measurement, as the engine finds it: the declared f0, else `fund` (hertz, `auto` or a
 *  signal's repeating frequency), else the run's repeating frequency after the settling time. */
function fundamentalOf(m: MeasureDef, t: ArrayLike<number>, y: ArrayLike<number>, sigs: Sig[] = []): number {
  if (m.f0 !== undefined) { if (!(m.f0 > 0)) throw new Fail(`The fundamental must be a positive number of hertz, not ${m.f0}.`); return m.f0; }
  const fund = String(m.fund ?? '').trim();
  if (fund && !/^auto$/i.test(fund)) {
    const hz = parseEng(fund);
    if (isFinite(hz)) { if (!(hz > 0)) throw new Fail(`The fundamental "${fund}" is not a positive frequency in hertz.`); return hz; }
    const s = find(sigs, fund);
    if (!s) throw new Fail(`The fundamental "${fund}" is not a frequency in hertz, "auto", or a signal of this run.`);
    const f = t.length >= 8 ? freqDuty(Array.from(t), Array.from(s.values))[0] : NaN;
    if (!(f > 0)) throw new Fail(`The signal "${fund}" named as the fundamental has no repeating edges to measure.`);
    return f;
  }
  const from = (t.length ? t[0] : 0) + Math.max(m.settle ?? 0, 0);
  const [x, yy] = windowOf(t, y, from, undefined);
  const f = x.length >= 8 ? freqDuty(x, yy)[0] : NaN;
  const span = x.length ? x[x.length - 1] - x[0] : 0;
  if (!(f > 0) || f * span < 3) throw new Fail('The run has no clean repeating tone with 3 periods to use as the fundamental. Give f0 in hertz.');
  return f;
}

/** The Fourier result of one THD measurement, or a Fail with the core's own message. */
export function fourierDetail(m: MeasureDef, t: ArrayLike<number>, y: ArrayLike<number>, sigs: Sig[] = []): FourierDetail {
  if (!fourierFn) throw new Fail(fourierWhy);
  const h = m.harmonics;
  if (h !== undefined && !(Number.isInteger(h) && h >= 1 && h <= 50)) throw new Fail(`Harmonics must be a whole number from 1 to 50, not ${h}.`);
  const p = m.periods;
  if (p !== undefined && !(Number.isInteger(p) && p >= 1)) throw new Fail(`Periods must be a whole number, at least 1, not ${p}.`);
  const band = bandOf(m);
  const f0 = fundamentalOf(m, t, y, sigs);
  let r: any;
  try { r = fourierFn(Float64Array.from(t), Float64Array.from(y), f0, h, undefined, p, m.settle); }
  catch (e) { const x = e as { message?: string }; throw new Fail(String(x?.message ?? e)); }
  const hs = (r.harmonics ?? []) as { n: number; freq: number; mag: number; norm_mag: number }[];
  const a1 = hs.find(x => x.n === 1)?.mag ?? 0;
  if (!(a1 > 0)) throw new Fail('The fundamental is zero.');
  // THD+N: everything above DC but the fundamental, from the core's rms and dc (the same formula as the engine)
  const h1 = a1 * a1 / 2;
  let rest = Math.max(Math.max(r.rms * r.rms - r.dc * r.dc, 0) - h1, 0);
  if (band) {
    const p = bandMeanSquare(t, y, r.from, r.to, band[0], band[1]);
    if (p === null) throw new Fail('The THD+N band could not be integrated: the window holds no samples.');
    rest = Math.max(p - (f0 >= band[0] && f0 <= band[1] ? h1 : 0), 0);
  }
  const thdn = Math.sqrt(rest) / Math.sqrt(h1);
  return { f0: r.f0, from: r.from, to: r.to, band, harmonics: hs.map(x => ({ n: x.n, freq: x.freq, mag: x.mag, normMag: x.norm_mag })), thd: r.thd, thdn };
}

function distortion(m: MeasureDef, t: ArrayLike<number>, y: ArrayLike<number>, sigs: Sig[] = []): number {
  const d = fourierDetail(m, t, y, sigs);
  const frac = m.kind === 'thd' ? d.thd : d.thdn;
  // the engine's floor: a fraction too small to read is -200 dB, never minus infinity
  return /^db$/i.test(m.unit ?? '') ? Math.max(20 * Math.log10(frac), -200) : 100 * frac;
}

/** The THD+N band `[low, high]` hertz, or null when neither `bw` nor `high_pass` bounds it (the engine's band_of). */
function bandOf(m: MeasureDef): [number, number] | null {
  if (m.kind === 'thd' || (m.bw === undefined && m.high_pass === undefined)) return null;
  const hp = m.high_pass ?? 0;
  if (!(isFinite(hp) && hp >= 0)) throw new Fail(`The THD+N high-pass must be zero or more hertz, not ${hp}.`);
  if (m.bw === undefined) return [hp, Infinity];
  if (!(isFinite(m.bw) && m.bw > 0)) throw new Fail(`The THD+N bandwidth must be a positive number of hertz, not ${m.bw}.`);
  if (hp >= m.bw) throw new Fail(`The THD+N high-pass (${hp} Hz) must be below its bandwidth (${m.bw} Hz).`);
  return [hp, m.bw];
}

/** The window's mean square in the band `[lo, hi]` hertz: a brickwall bin sum, the trapezoid Fourier integral of the raw
 *  samples over the core's window `[from, to]` (bins 1/span apart), as the engine's band_mean_square. */
function bandMeanSquare(t: ArrayLike<number>, y: ArrayLike<number>, from: number, to: number, lo: number, hi: number): number | null {
  const span = to - from;
  if (!(span > 0) || t.length < 2 || t.length !== y.length) return null;
  if (from < t[0] || to > t[t.length - 1] + 1e-12 * Math.abs(to)) return null;
  const x: number[] = [from], v: number[] = [interp(t, y, from)];
  for (let k = 0; k < t.length; k++) if (t[k] > from && t[k] < to) { x.push(t[k]); v.push(y[k]); }
  x.push(to); v.push(interp(t, y, Math.min(to, t[t.length - 1])));
  const df = 1 / span, k0 = Math.max(Math.ceil(lo / df), 1);
  const k1 = Math.min(isFinite(hi) ? Math.max(Math.floor(hi / df), 0) : Infinity, Math.floor((x.length - 1) / 2));
  let ms = 0;
  for (let k = k0; k <= k1; k++) {
    const th = 2 * Math.PI * k / span;
    let re = 0, im = 0;
    for (let j = 1; j < x.length; j++) {
      const dx = x[j] - x[j - 1], a0 = -th * (x[j - 1] - from), a1 = -th * (x[j] - from);
      re += dx * (v[j] * Math.cos(a1) + v[j - 1] * Math.cos(a0)) / 2;
      im += dx * (v[j] * Math.sin(a1) + v[j - 1] * Math.sin(a0)) / 2;
    }
    ms += 2 * (re * re + im * im) / (span * span);
  }
  return isFinite(ms) ? ms : null;
}
