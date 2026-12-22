// The transient's maximum step when the setup leaves it on Auto: chosen from the circuit, with the reason in words.
// Pure (no state, no DOM) so ui/tests/auto-step.test.mjs can check the rule.
//
// Why: a fixed default misses one circuit or the other. 1 us (the setup's old default) put 1 point in a period of a
// 1 MHz Colpitts oscillator (it read 4.6 % slow) and 400 000 steps into a 14 Hz astable that 4 000 steps resolve as
// well; stop / 1000 (the command line's default) left a relaxation oscillator sitting still and a Wien bridge 0.7 %
// slow. The step is the smallest of:
//   - a period of a source (sine, square, pulse, function generator, a block's switching frequency) / 50
//   - an RC time constant / 20, an LC period / 50 (parts sharing a net that moves) and the L / R of a series pair;
//     a transformer's windings count as inductors (a 1 mH Joule thief winding with its 1 k base resistor did not
//     oscillate at the stop time / 1000 = 2 us; 3.15 kHz at 1 us and finer)
//   - the stop time / 1000 (a smooth plot when nothing in the circuit sets a time scale)
//   - a slow edge of a source (a pulse's rise or fall, a ramp of a PWL source) / 5: a step that ends inside a 1 ms
//     ramp let a switch-off of a transistor lift its collector to 19 V on a 12 V supply (ngspice did the same at that
//     step). An edge so short that it would ask for more than 50 000 steps is left to the breakpoints at its corners
//     (the solver crosses it corner to corner, as a sharp edge)
//   - the PWM frequency a microcontroller's or a control block's code sets (pwm 25kHz, pwm(0, 20000.0, d)) / 50,
//     like a source: a 20 kHz bridge read at 100 us steps came back with the wrong waveform
// and it is rounded down to a short number (1, 1.5, 2, 2.5, 3, 4, 5, 6, 8 of a decade). Time constants are guesses
// from neighbouring parts, so they never ask for more than 50 000 steps over the stop time; a source's own period is
// what the circuit is driven at and goes down to stop / 10 000 000 (the pre-run notice then says the run is long).
import { eng } from '../../shell/format';
import { lossWants } from '../../engine/lossModel';

/** A part as the rule sees it: its type, parameters and the net of each pin (0 = ground). */
export interface StepPart { id: string; type: string; p?: Record<string, unknown>; nets: number[] }

export interface AutoStep {
  /** the maximum step (s) */
  value: number;
  /** what set it, as the setup shows it: "20 points per period of V2's 100 kHz source" */
  reason: string;
  /** the part (or parts) that set it, empty for the stop time */
  parts: string[];
  kind: 'source' | 'rc' | 'rl' | 'lc' | 'ring' | 'stop';
  /** the time constants asked for more steps than the limit: the value is the limit */
  limited?: boolean;
}

export const PTS_PER_SOURCE_PERIOD = 50;
export const PTS_PER_TIME_CONSTANT = 20;
export const PTS_PER_LC_PERIOD = 50;
export const PTS_PER_RUN = 1000;
export const PTS_PER_EDGE = 5;
/** Points per period of an inductor's ring with the device capacitance on its node: the trapezoidal rule reads a ring
 *  (2 pi / N)^2 / 12 slow, 0.5 % at 25 points (the ring of the inductive-load example: 1.2 % slow at 16 points). */
export const PTS_PER_RING = 25;
/** A ring the step budget resolves with fewer points than this is not chased (3 % slow at 10 points). */
export const MIN_PTS_PER_RING = 10;
/** The step the 0.3.8 app used when none was set. An ngspice run's Auto step is never coarser: a coarser maximum step
 *  made ngspice slower on a vendor-model boost converter (UC3843: 29.2 s at 10 us, 24.4 s at 1 us). */
export const STEP_038_APP = 1e-6;
export const MAX_GUESSED_STEPS = 50_000;
export const MAX_SOURCE_STEPS = 10_000_000;

/** Frequencies of the sources and blocks that set one when the part leaves it at its default (docs/DEVICES.md). */
const DEFAULT_FREQ: Record<string, number> = { vsin: 50, isin: 50, vsquare: 1e3, vfunc: 1e3, ifunc: 1e3, pwmgen: 1e5 };
/** Voltage sources whose second pin on a fixed net fixes the first (a cap across a DC supply never moves). */
const DC_SOURCE = new Set(['vdc', 'battery']);

function num(v: unknown): number {
  if (typeof v === 'number') return v;
  if (typeof v === 'string' && v.trim() !== '' && isFinite(Number(v))) return Number(v);
  return NaN;
}
const pos = (x: number) => isFinite(x) && x > 0;
const has = (p: Record<string, unknown>, k: string) => p[k] !== undefined && p[k] !== null && p[k] !== '';

const SOURCES = new Set(['vsin', 'isin', 'vpulse', 'vsquare', 'vfunc', 'ifunc']);

/** The time scale a source or block drives the circuit at: its period, or for a narrow pulse (a PWM at a small duty)
 *  twice the short part of the period (at least period / 50). Null when the part sets none. */
export function sourceScale(part: StepPart): { s: number; pulse: boolean } | null {
  const p = part.p ?? {};
  let period: number, short = NaN;
  if (part.type === 'vpulse') {
    const per = num(p.period), w = num(p.width);
    period = pos(per) ? per : 1e-5;
    short = pos(w) ? Math.min(w, period - w) : NaN;
  } else {
    let f = num(p.freq);
    if (!pos(f)) f = num(p.fsw);
    if (!pos(f)) f = DEFAULT_FREQ[part.type] ?? NaN;
    if (!pos(f)) return null;
    period = 1 / f;
    const duty = num(p.duty);
    if ((part.type === 'vsquare' || part.type === 'vfunc' || part.type === 'ifunc') && pos(duty) && duty < 1) short = Math.min(duty, 1 - duty) * period;
  }
  if (pos(short) && short < period / 4) return { s: Math.max(2 * short, period / 50), pulse: true };
  return { s: period, pulse: false };
}

/** The slow edges of a source: a pulse's or square's rise and fall (when set), a PWL source's shortest ramp. */
export function sourceEdges(part: StepPart): { s: number; what: string }[] {
  const p = part.p ?? {}, out: { s: number; what: string }[] = [];
  const edges = () => { for (const k of ['rise', 'fall']) { const v = num(p[k]); if (has(p, k) && pos(v)) out.push({ s: v, what: k === 'rise' ? 'rising edge' : 'falling edge' }); } };
  if (part.type === 'vpulse' || part.type === 'vsquare') edges();
  else if ((part.type === 'vfunc' || part.type === 'ifunc') && /^(square|sq)?$/i.test(String(p.wave ?? ''))) edges();
  else if (part.type === 'vpwl' && Array.isArray(p.points)) {
    let best = Infinity;
    const pts = (p.points as unknown[]).filter((q): q is unknown[] => Array.isArray(q)).map(q => [num(q[0]), num(q[1])]).filter(q => isFinite(q[0]) && isFinite(q[1])).sort((a, b) => a[0] - b[0]);
    for (let i = 1; i < pts.length; i++) { const dt = pts[i][0] - pts[i - 1][0]; if (dt > 0 && pts[i][1] !== pts[i - 1][1] && dt < best) best = dt; }
    if (pos(best)) out.push({ s: best, what: 'shortest ramp' });
  }
  return out;
}

/** A frequency as code writes it: 25kHz, 1.5 MHz, 20000.0, 200e3 (NaN when it is no number). */
export function codeFreq(text: string): number {
  const m = /^([0-9]*\.?[0-9]+(?:e[+-]?[0-9]+)?)\s*(meg|[GMkm]?)\s*(hz)?$/i.exec(text.trim());
  if (!m) return NaN;
  const mult: Record<string, number> = { '': 1, k: 1e3, K: 1e3, M: 1e6, G: 1e9, m: 1e-3 };
  const u = m[2].toLowerCase() === 'meg' ? 1e6 : mult[m[2]] ?? 1;
  return Number(m[1]) * u;
}

/** The PWM frequencies the code of a microcontroller (pin X pwm 25kHz, pwm(X, 25kHz, d); analogWrite on its own is
 *  490 Hz) or a control block (pwm(0, 20000.0, d), timer_pwm(0, 100e3, d)) sets, in Hz. */
export function codeFreqs(part: StepPart): number[] {
  if (part.type !== 'mcu' && part.type !== 'ctrl') return [];
  const code = typeof part.p?.code === 'string' ? (part.p.code as string).replace(/\/\/[^\n]*/g, '') : '';
  const out: number[] = [];
  for (const m of code.matchAll(/\bpwm\s+([0-9][0-9.eE+-]*\s*[a-zA-Z]*)/g)) out.push(codeFreq(m[1]));
  for (const m of code.matchAll(/\b(?:timer_)?pwm\s*\(\s*[^,()]+,\s*([0-9][0-9.eE+-]*\s*[a-zA-Z]*)\s*[,)]/g)) out.push(codeFreq(m[1]));
  if (part.type === 'mcu' && !out.length && /\banalogWrite\s*\(/.test(code)) out.push(490);
  return out.filter(pos);
}

/** The windings of a transformer (xfmr: p1, p2, s1, s2) as inductors: lp, and lp times ratio squared. */
export function windings(q: StepPart): { l: number; nets: number[] }[] {
  if (q.type !== 'xfmr' || q.nets.length < 4) return [];
  const lp = num(q.p?.lp), ratio = num(q.p?.ratio), L = pos(lp) ? lp : 1e-3, k = pos(ratio) ? ratio : 1;
  return [{ l: L, nets: [q.nets[0], q.nets[1]] }, { l: L * k * k, nets: [q.nets[2], q.nets[3]] }];
}

/** The capacitance a semiconductor puts on each of its pins (F), from its own parameters (docs/DEVICES.md): a diode's
 *  or LED's cj0 on both pins; a MOSFET's cgd and cbd (and a VDMOS body diode's cjo) on the drain, cgs + cgd on the gate,
 *  cgs and cbs on the source; a BJT's cjc (+ cjs) on the collector, cje + cjc on the base, cje on the emitter; an IGBT's
 *  and a JFET's cgd / cgs like a MOSFET's. Zero-bias values: the most a junction has. */
export function pinCaps(q: StepPart): number[] {
  const p = q.p ?? {};
  const c = (...keys: string[]) => keys.reduce((s, k) => { const v = num(p[k]); return s + (pos(v) ? v : 0); }, 0);
  // a loss model is an ideal switch: its part's capacitances take no part in the run (autostep.rs pin_caps)
  if (lossWants(q)) return [];
  switch (q.type) {
    case 'diode': case 'led': { const j = c('cj0') || c('cjo'); return [j, j]; }
    case 'nmos': case 'pmos': {
      const body = c('cj0') || c('cjo');
      return [c('cgd', 'cbd') + body, c('cgs', 'cgd'), c('cgs', 'cbs') + body, 0];
    }
    case 'igbt': case 'njf': case 'pjf': return [c('cgd'), c('cgs', 'cgd'), c('cgs')];
    case 'npn': case 'pnp': return [c('cjc', 'cjs'), c('cje', 'cjc'), c('cje')];
    default: return [];
  }
}

/** Nets that never move: ground and the far side of DC supplies tied to it (repeated through stacked supplies). */
export function fixedNets(parts: StepPart[]): Set<number> {
  const fixed = new Set<number>([0]);
  for (let grew = true; grew;) {
    grew = false;
    for (const q of parts) {
      if (!DC_SOURCE.has(q.type) || q.nets.length < 2) continue;
      const [a, b] = q.nets;
      if (fixed.has(a) && !fixed.has(b)) { fixed.add(b); grew = true; }
      else if (fixed.has(b) && !fixed.has(a)) { fixed.add(a); grew = true; }
    }
  }
  return fixed;
}

/** Round down to 1, 1.5, 2, 2.5, 3, 4, 5, 6 or 8 times a power of ten. */
export function niceDown(x: number): number {
  if (!pos(x)) return x;
  const e = Math.floor(Math.log10(x)), m = x / Math.pow(10, e);
  const steps = [1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10];
  let k = 0;
  while (k + 1 < steps.length && steps[k + 1] <= m * (1 + 1e-9)) k++;
  return Number((steps[k] * Math.pow(10, e)).toPrecision(3));
}

const t = (s: number) => eng(s, 's').replace(/[⁠]/g, '');
const hz = (f: number) => eng(f, 'Hz').replace(/[⁠]/g, '');

interface Cand { step: number; kind: AutoStep['kind']; parts: string[]; reason: string }

/** The Auto maximum step for a transient to `stop` seconds of these parts, or null for a stop time that is no time.
 *  `ngspice`: the run goes through ngspice (vendor models in the desktop app). Only the source-derived limits and the
 *  stop time count then: ngspice picks its own internal steps, and a guessed RC limit (40 ns on the LM5116 buck
 *  example) made a vendor model fail there that ran at 0.3.8's 1 us. */
export function autoMaxStep(parts: StepPart[], stop: number, opts: { ngspice?: boolean } = {}): AutoStep | null {
  if (!pos(stop) || !isFinite(stop)) return null;
  const cands: Cand[] = [];
  // sources and blocks that set a frequency
  for (const q of parts) {
    const sc = sourceScale(q);
    if (!sc || !pos(sc.s)) continue;
    const what = SOURCES.has(q.type) ? 'source' : 'frequency';
    cands.push({
      step: sc.s / PTS_PER_SOURCE_PERIOD, kind: 'source', parts: [q.id],
      reason: sc.pulse ? `${PTS_PER_SOURCE_PERIOD} points per ${t(sc.s)} of ${q.id}'s narrow pulse` : `${PTS_PER_SOURCE_PERIOD} points per period of ${q.id}'s ${hz(1 / sc.s)} ${what}`,
    });
  }
  // a slow edge of a source: a few points across it (one shorter than the step is crossed like a sharp one)
  for (const q of parts) for (const e of sourceEdges(q)) {
    const step = e.s / PTS_PER_EDGE;
    if (step < stop / MAX_GUESSED_STEPS) continue;
    cands.push({ step, kind: 'source', parts: [q.id], reason: `${PTS_PER_EDGE} points across the ${t(e.s)} ${e.what} of ${q.id}` });
  }
  // the PWM a microcontroller's or control block's code drives
  for (const q of parts) {
    const fs = codeFreqs(q);
    if (!fs.length) continue;
    const f = Math.max(...fs);
    cands.push({ step: 1 / f / PTS_PER_SOURCE_PERIOD, kind: 'source', parts: [q.id], reason: `${PTS_PER_SOURCE_PERIOD} points per period of ${q.id}'s ${hz(f)} PWM` });
  }
  // time constants of the passive parts that share a net which moves
  const fixed = fixedNets(parts);
  const onNet = new Map<number, StepPart[]>();
  for (const q of parts) for (const n of new Set(q.nets)) { if (fixed.has(n)) continue; let l = onNet.get(n); if (!l) onNet.set(n, l = []); l.push(q); }
  const neighbours = (q: StepPart, type: string) => {
    const out = new Map<string, StepPart>();
    for (const n of new Set(q.nets)) for (const o of onNet.get(n) ?? []) if (o.type === type && o !== q) out.set(o.id, o);
    return [...out.values()];
  };
  const value = (q: StepPart, key: string, def: number) => { const v = num(q.p?.[key]); return pos(v) ? v : def; };
  for (const c of parts) {
    if (c.type !== 'cap' || c.nets.every(n => fixed.has(n))) continue;
    const C = value(c, 'c', 1e-6);
    for (const r of neighbours(c, 'res')) {
      const tau = value(r, 'r', 1000) * C;
      cands.push({ step: tau / PTS_PER_TIME_CONSTANT, kind: 'rc', parts: [c.id, r.id], reason: `${PTS_PER_TIME_CONSTANT} points per time constant of ${c.id} and ${r.id} (${t(tau)})` });
    }
    for (const l of neighbours(c, 'ind')) {
      const per = 2 * Math.PI * Math.sqrt(value(l, 'l', 1e-3) * C);
      cands.push({ step: per / PTS_PER_LC_PERIOD, kind: 'lc', parts: [l.id, c.id], reason: `${PTS_PER_LC_PERIOD} points per period of ${l.id} with ${c.id} (${hz(1 / per)})` });
    }
    // a transformer's winding is an inductor too
    for (const x of parts) for (const w of windings(x)) {
      if (!w.nets.some(n => !fixed.has(n) && c.nets.includes(n))) continue;
      const per = 2 * Math.PI * Math.sqrt(w.l * C);
      cands.push({ step: per / PTS_PER_LC_PERIOD, kind: 'lc', parts: [x.id, c.id], reason: `${PTS_PER_LC_PERIOD} points per period of ${x.id} with ${c.id} (${hz(1 / per)})` });
    }
  }
  // L / R only for a resistor in series with the inductor (a net with just the two): a resistor that merely shares a
  // node (a bias resistor beside an RF choke) is no time constant of it
  for (const l of parts) {
    if (l.type !== 'ind' || l.nets.every(n => fixed.has(n))) continue;
    const L = value(l, 'l', 1e-3);
    for (const n of new Set(l.nets)) {
      const on = onNet.get(n) ?? [];
      const r = on.length === 2 ? on.find(o => o !== l && o.type === 'res') : undefined;
      if (!r) continue;
      const tau = L / value(r, 'r', 1000);
      cands.push({ step: tau / PTS_PER_TIME_CONSTANT, kind: 'rl', parts: [l.id, r.id], reason: `${PTS_PER_TIME_CONSTANT} points per time constant of ${l.id} and ${r.id} (${t(tau)})` });
    }
  }
  for (const x of parts) for (const w of windings(x)) {
    for (const n of new Set(w.nets)) {
      if (fixed.has(n)) continue;
      const on = onNet.get(n) ?? [];
      const r = on.length === 2 ? on.find(o => o !== x && o.type === 'res') : undefined;
      if (!r) continue;
      const tau = w.l / value(r, 'r', 1000);
      cands.push({ step: tau / PTS_PER_TIME_CONSTANT, kind: 'rl', parts: [x.id, r.id], reason: `${PTS_PER_TIME_CONSTANT} points per time constant of ${x.id} and ${r.id} (${t(tau)})` });
    }
  }
  // the ring of an inductor with the capacitance of the semiconductors on its node, or on the far side of a resistor in
  // series with it: a switch that turns off leaves that node ringing at 1 / (2 pi sqrt(L C)) (two 100 mH relay coils
  // with a MOSFET's 150 pF cgd ring at 41.1 kHz; at the stop time / 1000 = 20 us it read 38.7 kHz)
  const coils: { id: string; l: number; dcr: number; nets: number[]; part: StepPart }[] = [];
  for (const q of parts) {
    if (q.type === 'ind' && q.nets.length >= 2) { const r = num(q.p?.dcr); coils.push({ id: q.id, l: value(q, 'l', 1e-3), dcr: pos(r) ? r : 0, nets: q.nets.slice(0, 2), part: q }); }
    for (const w of windings(q)) coils.push({ id: q.id, l: w.l, dcr: 0, nets: w.nets, part: q });
  }
  for (const coil of coils) {
    for (const n of new Set(coil.nets)) {
      if (fixed.has(n)) continue;
      const nodes: { net: number; r: number }[] = [{ net: n, r: 0 }];
      const on = onNet.get(n) ?? [];
      const r = on.length === 2 ? on.find(o => o !== coil.part && o.type === 'res') : undefined;
      const far = r?.nets.find(m => m !== n);
      if (r && far !== undefined && !fixed.has(far)) nodes.push({ net: far, r: value(r, 'r', 1000) });
      for (const node of nodes) {
        let cDev = 0, cAll = 0;
        const who: string[] = [];
        for (const q of onNet.get(node.net) ?? []) {
          if (q === coil.part) continue;
          if (q.type === 'cap') { if (q.nets.includes(node.net) && !q.nets.every(m => m === node.net)) cAll += value(q, 'c', 1e-6); continue; }
          const pc = pinCaps(q);
          let c = 0;
          q.nets.forEach((m, k) => { if (m === node.net) c += pc[k] ?? 0; });
          if (c > 0) { cDev += c; who.push(q.id); }
        }
        if (!(cDev > 0)) continue;
        const C = cDev + cAll, per = 2 * Math.PI * Math.sqrt(coil.l * C);
        // a series resistance (with the coil's own dcr) above 2 sqrt(L / C) damps the node: no ring
        if (node.r + coil.dcr >= 2 * Math.sqrt(coil.l / C)) continue;
        // a ring the step budget cannot resolve with MIN_PTS_PER_RING points is left alone, like a sharp edge: a step
        // that still misses it costs time and reads it no better (a 318 kHz motor ring over 60 ms, 50 000 steps of
        // 1.2 us: 7.9x the run time, the same result)
        if (per / MIN_PTS_PER_RING < stop / MAX_GUESSED_STEPS) continue;
        cands.push({ step: per / PTS_PER_RING, kind: 'ring', parts: [coil.id, ...who],
          reason: `${PTS_PER_RING} points per period of the ring of ${coil.id} with the capacitance of ${who.join(', ')} (${hz(1 / per)})` });
      }
    }
  }
  const cap038 = !!opts.ngspice && stop / PTS_PER_RUN > STEP_038_APP;
  let best: Cand = { step: cap038 ? STEP_038_APP : stop / PTS_PER_RUN, kind: 'stop', parts: [],
    reason: cap038 ? `${t(STEP_038_APP)}, the step 0.3.8 used: no source needs a finer one, and ngspice steps finer where vendor models need it`
      : opts.ngspice ? `${PTS_PER_RUN} points over the stop time: no source is faster, and ngspice steps finer where vendor models need it`
      : `${PTS_PER_RUN} points over the stop time: no source or time constant in the circuit is faster` };
  let limited = false;
  for (const c of cands) {
    if (opts.ngspice && c.kind !== 'source') continue;
    const floor = c.kind === 'source' ? stop / MAX_SOURCE_STEPS : stop / MAX_GUESSED_STEPS;
    const s = Math.max(c.step, floor);
    // (a tie goes to the part: its reason says more than the stop time)
    if (s < best.step * (1 + 1e-9) && (s < best.step * (1 - 1e-9) || best.kind === 'stop')) { best = { ...c, step: s }; limited = s > c.step; }
  }
  const out: AutoStep = { value: niceDown(best.step), reason: best.reason, parts: best.parts, kind: best.kind };
  if (limited) { out.limited = true; out.reason += `, limited to ${(best.kind === 'source' ? MAX_SOURCE_STEPS : MAX_GUESSED_STEPS).toLocaleString('en-US')} steps over the stop time`; }
  return out;
}

/** Parts with vendor models, which the desktop app runs in ngspice (as adapters.ts needsAccurate and Rust
 *  bs_models::accurate::needs_accurate). */
export function vendorModels(parts: { type: string; p?: Record<string, unknown> }[]): boolean {
  return parts.some(q => {
    const p = q.p ?? {};
    const s = (k: string) => typeof p[k] === 'string' && p[k] !== '';
    return (s('model') && ('lib' in p || 'modelId' in p)) || s('modelId') || q.type === 'subckt';
  });
}

/** The setup text that means Auto: empty or "auto". */
export function isAutoText(text: string | undefined): boolean {
  const s = (text ?? '').trim().toLowerCase();
  return s === '' || s === 'auto';
}
