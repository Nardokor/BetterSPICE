// JsEngine: TypeScript live engine.
// Dense MNA, backward Euler, Newton with junction limiting, step halving, exact diagnostics.
import { copyState, sameState, unmoved } from './stateCompare';
import { withPowerSources, powerConflicts, formatFlagVoltage } from '../powerSource';
import type { AdvanceReport, BscDoc, Diag, Frame, LiveEngine, Pt } from '../types';
import { pkey, gndDomain } from '../types';
import { buildTopology, describeNet, type Topology } from '../topology';
import { bypassOf } from '../../editor/bypass';
import './loss';
import { DEVICES, IsoGnd, nv, CONV, VSRC_TYPES, ISRC_TYPES, dcGroups, guardOn, guardOff, Dev, type Ctx, type LteRec, PASSIVE_STRUCT_KEYS, PASSIVE_TYPES } from './devices';
/** whether a part has its own method `m` (not Dev's, which does nothing: stamps nothing, records nothing, no event, no
 *  limit, no breakpoint): the engine's loops of one kind visit only those parts, in the same order */
const owns = (d: Dev, m: 'stampZ' | 'stampNL' | 'lte' | 'event' | 'maxStep' | 'nextBreakpoint') => d[m] !== Dev.prototype[m];
import { Lu } from './solver';
import { J2_DEVICES, J2_DISCRETE, J2_OVERRIDE, j2DcGroups } from './j2';
import { DigitalLog } from './j2/digital';
import type { DbgCmd, DbgState } from '../mcuDebugTypes';
import { J1_DEVICES, J1_DISCRETE, j1DcGroups } from './j1';
import { J4_DEVICES, J4_DISCRETE, j4DcGroups } from './j4';
import { J6_DEVICES, J6_DISCRETE, J6_OVERRIDE, j6DcGroups } from './j6';

// as bs-engine's gmin: 1 nS from every node to ground leaked as much as an isolated ground's 1 GΩ barrier, once per
// node of the domain
const GMIN = 1e-12;
/** The gmin a circuit starts again with when its first step is too near singular for 1 pS (a node held only by off
 *  transistors: the CMOS Schmitt trigger example halted with E_SINGULAR in the JS engine at 1 pS, ran at this). */
const GMIN_SAFE = 1e-9;
/** engine.rs DEFAULT_ITL_TRAN: Newton iterations of a transient step, lifted one at a time up to 5 times as many while
 *  the update still walks one way (engine.rs newton) */
const MAX_ITER = 20;
/** engine.rs Opts::default, the truncation-error control of the live view (SimOptions::default): reltol, abstol, chgtol,
 *  trtol, hmin */
export const LTE_OPTS = { reltol: 1e-3, abstol: 1e-12, chgtol: 1e-14, trtol: 7, hmin: 1e-15 };
/** engine.rs Opts::default vntol: the absolute voltage tolerance of the Newton test */
const VNTOL = 1e-6;
/** engine.rs LTE_NEWTON_GAP: a Newton failure at a step this much shorter than the last step the truncation check turned
 *  down (but Newton solved) takes that step as it stands. */
const LTE_NEWTON_GAP = 1e-3;
/** engine.rs jump: the Newton iterations of the one backward-Euler step of the full size that jumps a state no small step
 *  can reach (a regenerative pair flipping) */
const JUMP_ITER = 200;
/** engine.rs ringing guard: consecutive accepted trapezoidal steps at which a derivative reverses direction that open a
 *  Gear-2 window (RING_RUN), the window's length (RING_GEAR_STEPS), the smallest alternation it acts on for a charge's
 *  current (A) and a flux's voltage (V), and relative to the largest |dq/dt| the state had so far (RING_REL). */
const RING_RUN = 3;
const RING_GEAR_STEPS = 4;
const RING_FLOOR_I = 1e-6;
const RING_FLOOR_V = 1e-3;
const RING_REL = 1e-3;
/** The integration method the circuit's Setup names (`sim.simulate.method`), as the Rust engine reads it
 *  (`Method::from_setup`): trap (also trapezoidal), gear (also gear2), be (also euler); anything else is the trapezoidal
 *  rule. */
function setupMethod(doc: BscDoc): 'trap' | 'gear' | 'be' {
  const m = (doc.sim?.simulate as { method?: unknown } | undefined)?.method;
  const s = typeof m === 'string' ? m.trim().toLowerCase() : '';
  return s === 'gear' || s === 'gear2' ? 'gear' : s === 'be' || s === 'euler' ? 'be' : 'trap';
}
/** diag.rs eng(v, unit): three decimals in the engineering prefix, trailing zeros dropped */
const fmtEng = (v: number, unit: string) => {
  const a = Math.abs(v);
  if (!isFinite(v)) return `${v} ${unit}`;
  if (a === 0) return `0 ${unit}`;
  if (a < 1e-15) return `${v.toExponential(2)} ${unit}`;
  if (a >= 1e15) return `${v.toExponential(3)} ${unit}`;
  for (const [m, p] of [[1e12, 'T'], [1e9, 'G'], [1e6, 'M'], [1e3, 'k'], [1, ''], [1e-3, 'm'], [1e-6, 'µ'], [1e-9, 'n'], [1e-12, 'p'], [1e-15, 'f']] as [number, string][]) {
    if (a >= m * 0.9995) return `${(v / m).toFixed(3).replace(/0+$/, '').replace(/\.$/, '')} ${p}${unit}`;
  }
  return `${v} ${unit}`;
};
const fmtS = (v: number) => fmtEng(v, 's');
const fmtSiemens = (v: number) => fmtEng(v, 'S');
/** The operating point at load (D13): backward-Euler steps at t = 0 from the live step up to OP_DT, where a capacitor is
 *  open (C / OP_DT) and an inductor a short (OP_DT / L), until nothing moves any more. */
const OP_DT = 1e6;
const OP_PASSES = 40;
const OP_ITER = 150;
/** Parts that keep their starting state at the operating point (none: a script's controller takes part in the rounds
 *  below, so its init and its first step at t = 0 run there, as ctrl.rs accept does at the DC point). */
const OP_HOLD = new Set<string>();
/** Parts with a discrete state (Dev.event): it stays as it is while the operating point is solved, then every part takes
 *  the state that solution gives and the point is solved again while any changes (engine.rs op_from). */
const DISCRETE = new Set(['ctrl', 'gate', 'comparator', 'timer555', 'pwmgen', 'fuse', 'not', 'and', 'or', 'nand', 'nor', 'xor', 'dff', 'counter4', 'jkff', 'tff', 'dlatch', 'srlatch', 'vswitch', ...J2_DISCRETE, ...J1_DISCRETE, ...J4_DISCRETE, ...J6_DISCRETE]);
/** Edge-triggered logic: settles at the operating point without clock edges (logic.rs: no clock events at DC). */
const OP_NO_EDGE = new Set(['dff', 'jkff', 'tff', 'counter4']);
/** engine.rs EVENT_TOL: a step that sees a discrete state change is cut until it is at most this long, so the change
 *  happens within EVENT_TOL of the crossing. */
export const EVENT_TOL = 1e-9;

function diag(code: string, message: string, fix: string, parts: string[] = [], at: Pt[] = [], severity: 'error' | 'warning' = 'error', time: number | null = null): Diag {
  return { severity, code, message, fix, parts, at, time, source: 'js' };
}

/** devices/mod.rs is_passthrough: the part types whose pins hold a floating net without making it an error (checks.rs) */
const PASSTHROUGH = new Set(['probe', 'label', 'conn', 'sw', 'switch', 'net_tie', 'jumper', 'testpoint', 'tp', 'mount', 'subckt', 'fuse', 'relay', 'relay_latch']);
/** the part types heat() gives a junction temperature */
const HEAT_TYPES = new Set(['reg', 'vref', 'opamp']);
export class JsEngine implements LiveEngine {
  readonly name = 'js';
  private doc!: BscDoc;
  private topo!: Topology;
  private devs: Dev[] = [];
  private devOfPart: (Dev | null)[] = [];
  private N = 1;
  private S = 0;
  private Alin = new Float64Array(0);
  private A = new Float64Array(0);
  private z = new Float64Array(0);
  private x = new Float64Array(0);
  private xPrev = new Float64Array(0);
  private lu = new Lu();
  private linDirty = true;
  private factorValid = false;
  private hasPerStep = false;
  private hasNL = false;
  private hasIter = false;
  private t = 0;
  private _dt = 20e-6;
  private ok = false;
  private trap = true;
  private v = new Float64Array(1);
  private pinZero: number[][] = [];
  iters = 0;
  private gmin = GMIN;
  /** the share of the independent sources (engine.rs srcfact): below 1 only in dcRetry's source stepping */
  private srcFact = 1;
  /** dcRetry's pseudo-transient continuation: the solution every net is tied to through the stepping gmin (engine.rs
   *  ptran_ref), else null */
  private ptranRef: Float64Array | null = null;
  /** the restart of a first step too near singular puts GMIN_SAFE on every node, not only on the weak nets */
  private gminAll = false;
  /** the nets without a DC path to ground (engine.rs weak_nets), which get gmin */
  private weak: number[] = [];
  /** the next step (engine.rs h), the step before a breakpoint cut it (save_delta), the integration order (order1:
   *  backward Euler, else the trapezoidal rule), accepted points since the last restart (npts) and the smallest step
   *  (delmin) */
  private hNext = 0;
  private saveDelta = Infinity;
  private order1 = true;
  private npts = 0;
  private delmin = 1e-15;
  /** the integration states (engine.rs States): q of the three accepted points before the step (q[1..3]), the derivative
   *  at the last one (c[1]), and the times of the last four accepted points; rec holds q[0] and c[0] of the step solved */
  private stQ: Float64Array[] = [new Float64Array(0), new Float64Array(0), new Float64Array(0)];
  private stC1 = new Float64Array(0);
  private times = [0, 0, 0, 0];
  private rec: LteRec = { q: [], c: [], flux: [] };
  /** the trapezoidal ringing guard (engine.rs watch_ringing): per state the run of reversals, the largest |dq/dt| so far,
   *  dq/dt two accepted steps back and the size of the last zig-zag; Gear-2 steps left in the window; what it did */
  private ringRun = new Uint8Array(0);
  private ringPeak = new Float64Array(0);
  private ringPrev = new Float64Array(0);
  private ringAmp = new Float64Array(0);
  private gearLeft = 0;
  private ring = { windows: 0, gearSteps: 0, first: 0, last: 0, part: null as string | null };
  /** the guard's note, given once (live.rs ring_note_once), for the next advance */
  private notes: Diag[] = [];
  /** the live convergence doctor's settings (live.rs rescue_step), kept once a rung worked: Newton iterations of a
   *  transient step, Gear-2 throughout, a cap on the max step */
  private itl = MAX_ITER;
  private gear2 = false;
  private msCap = Infinity;
  /** accepted transient steps and steps the truncation check or an event turned down */
  steps = 0;
  rejected = 0;
  /** the part whose state set the last truncation-limited step (engine.rs lte_dev) */
  private recOwner: Dev[] = [];
  lteDev: string | null = null;
  /** Called after every accepted step (a test samples every step of this engine, as the WASM sampler does). */
  onStep: (() => void) | null = null;

  load(doc: BscDoc): Diag[] {
    this.t = 0;
    this.steps = 0;
    this.rejected = 0;
    this.gmin = GMIN;
    this.itl = MAX_ITER; this.gear2 = false; this.msCap = Infinity; this.gminAll = false;
    const diags = this.build(doc, null);
    // the WASM engine starts at the DC operating point unless the circuit starts at rest or gives a capacitor or
    // inductor an initial value (live.rs Live::new, analysis.rs needs_uic): so does this one
    const rest = (doc.sim as any)?.start === 'rest' || doc.parts.some(p => (p.type === 'cap' || p.type === 'ind') && p.p?.ic != null);
    if (this.ok && !rest && !this.operatingPoint(diags)) {
      diags.push(diag('W_OP', 'The JS live engine found no operating point, so this circuit starts with every node at 0 V.',
        'Use the WASM engine or Simulate for the starting values.', [], [], 'warning', 0));
    }
    // engine.rs uic_start: every node at 0 V, then every part's accept at the DC point there, so a part with a discrete state
    // takes the state its inputs at 0 V give (a NOR gate with both inputs low starts high, where it started low here: the
    // synchronous boost's gate drive began 5 V apart from WASM's). The flag uic marks the point as not a settled DC point:
    // a part that would latch a current or a fault from it starts at rest instead (engine.rs AcceptCtx uic).
    if (this.ok && rest && this.S > 0) {
      const c: Ctx = { S: this.S, A: this.A, z: this.z, x: this.x, t: 0, dt: OP_DT, trap: false, dc: true, uic: true, ms: this._dt };
      for (const d of this.devs) {
        if (!DISCRETE.has(d.part.type) && d.stateTag !== 'loss') continue;
        d.changed = false; d.dcAccept(c); d.changed = false;
        if (d.matrixChanged) { d.matrixChanged = false; this.linDirty = true; this.factorValid = false; }
      }
    }
    this.startTran();
    this.startDigital();
    return diags;
  }

  /** engine.rs start_tran (live, no stop time): the first step is a hundredth of the max step (or less before a
   *  breakpoint), order 1, and keeps its size once. */
  private startTran() {
    const ms = this.maxStepNow();
    const gap = this.nextBp() - this.t;
    this.saveDelta = ms;
    this.hNext = Math.max(Math.min(ms / 10, 0.1 * Math.min(ms, gap)) / 10, 1e-18);
    this.delmin = isFinite(ms) ? Math.min(1e-11 * ms, LTE_OPTS.hmin) : LTE_OPTS.hmin;
    this.order1 = true;
    this.npts = 0;
    this.gearLeft = 0;
    this.ring = { windows: 0, gearSteps: 0, first: 0, last: 0, part: null };
    this.ringRun = new Uint8Array(0);
    this.freezeStates();
  }

  /** The parts' integration states at the present solution (engine.rs: the states its load at the solution recorded). */
  private collect(c: Ctx): number {
    const r = this.rec, own = this.recOwner;
    r.n = 0;
    for (const k of this.lteIdx) {
      const d = this.devs[k], n0 = r.n;
      d.lte(c, r);
      for (let k = n0; k < r.n; k++) own[k] = d;
    }
    const n = r.n;
    if (r.q.length !== n) { r.q.length = n; r.c.length = n; r.flux.length = n; }
    if (own.length !== n) own.length = n;
    r.n = undefined;
    return n;
  }

  /** engine.rs States::freeze after the DC point or an edit: the present charges are the whole history, the derivatives 0,
   *  and every past time the present one. */
  private freezeStates() {
    const c: Ctx = { S: this.S, A: this.A, z: this.z, x: this.x, t: this.t, dt: OP_DT, trap: false, dc: true, ms: this._dt };
    // a circuit the build refused (no ground, a bad part) has parts that never get stamped: no states to take
    const n = this.S && this.ok ? this.collect(c) : 0;
    const q = Float64Array.from(this.rec.q.slice(0, n));
    this.stQ = [q, q.slice(), q.slice()];
    this.stC1 = new Float64Array(n);
    this.times = [this.t, this.t, this.t, this.t];
  }

  /** engine.rs lte_step: the step the truncation error of the step just solved (h, its states in rec) allows, from the
   *  divided differences of the charges (ngspice CKTterr). Order 1 needs two past points, order 2 three; INFINITY when
   *  there is not enough history. */
  private lteStep(h: number, trap: boolean): number {
    const q0 = this.rec.q, c0 = this.rec.c, ns = q0.length;
    const need = trap ? 2 : 1;
    if (ns === 0 || this.npts < need || ns !== this.stC1.length) { this.lteDev = null; return Infinity; }
    const o = LTE_OPTS, [q1, q2, q3] = this.stQ, c1 = this.stC1;
    const t0 = this.t + h, [t1, t2, t3] = this.times;
    let best = Infinity, who: Dev | null = null;
    for (let i = 0; i < ns; i++) {
      const a = q0[i], b = q1[i], cc = q2[i], d = q3[i];
      // cktterr.c: volttol = abstol + reltol max(|ccap0|, |ccap1|) for charges and fluxes alike
      const tol = this.solveNoise * Math.max(o.abstol + o.reltol * Math.max(Math.abs(c0[i]), Math.abs(c1[i])), o.reltol * Math.max(Math.abs(a), Math.abs(b), o.chgtol) / h);
      const d10 = (a - b) / (t0 - t1), d11 = (b - cc) / (t1 - t2);
      const d2a = (d10 - d11) / (t0 - t2);
      let hn: number;
      if (trap) {
        const d12 = (cc - d) / (t2 - t3), d2b = (d11 - d12) / (t1 - t3), d3 = (d2a - d2b) / (t0 - t3);
        // trapCoeff[1] = 1/12, del = sqrt(trtol tol / max(abstol, |dd3| / 12)); BDF2's error constant at a constant step is
        // 2/9 against the trapezoidal rule's 1/12
        const e = Math.max(Math.abs(d3) / 12 * (this.gear2 || this.gearLeft > 0 ? 8 / 3 : 1), o.abstol);
        if (!isFinite(e)) continue;
        hn = Math.sqrt(o.trtol * tol / e);
      } else {
        const e = Math.max(0.5 * Math.abs(d2a), o.abstol);
        if (!isFinite(e)) continue;
        hn = o.trtol * tol / e;
      }
      if (hn < best) { best = hn; who = this.recOwner[i] ?? null; }
    }
    this.lteDev = who ? who.id : null;
    return best;
  }

  /** engine.rs watch_ringing at the acceptance of a step (`trap`: the step used the trapezoidal rule; rec.c holds its
   *  derivatives, stC1 the previous step's). A state rings when its derivative reverses direction at every accepted
   *  trapezoidal step (a zig-zag larger than a floor) for RING_RUN steps in a row without growing: the next RING_GEAR_STEPS
   *  steps then use Gear-2, which damps a stiff mode, and the trapezoidal rule resumes. */
  private watchRinging(trap: boolean, t: number) {
    const c0 = this.rec.c, ns = c0.length;
    if (ns !== this.stC1.length) return;
    if (this.ringRun.length !== ns) {
      this.ringRun = new Uint8Array(ns); this.ringPeak = new Float64Array(ns); this.ringPrev = this.stC1.slice(); this.ringAmp = new Float64Array(ns);
    }
    if (!trap) { this.ringRun.fill(0); this.ringAmp.fill(0); this.ringPrev.set(this.stC1); return; }
    let hit = -1;
    for (let i = 0; i < ns; i++) {
      const a = c0[i], b = this.stC1[i], cc = this.ringPrev[i];
      this.ringPrev[i] = b;
      this.ringPeak[i] = Math.max(this.ringPeak[i], Math.abs(a));
      const floor = Math.max(this.rec.flux[i] ? RING_FLOOR_V : RING_FLOOR_I, RING_REL * this.ringPeak[i]);
      // a zig-zag: the derivative reverses direction at this point, by more than the floor; for c = m + a (-1)^n the
      // zig-zag (d1 - d2) / 4 is a
      const d1 = a - b, d2 = b - cc, amp = 0.25 * Math.abs(d1 - d2), last = this.ringAmp[i];
      this.ringAmp[i] = 0;
      if (d1 * d2 < 0 && amp > floor) {
        this.ringAmp[i] = amp;
        // a zig-zag that grows is an unstable mode (an oscillator starting), not a stiff one: only one that does not grow counts
        const r = this.ringRun[i];
        this.ringRun[i] = r > 0 && amp > last ? 0 : Math.min(255, r + 1);
        if (this.ringRun[i] >= RING_RUN && hit < 0) hit = i;
      } else this.ringRun[i] = 0;
    }
    if (hit >= 0) {
      this.ringRun.fill(0);
      this.gearLeft = RING_GEAR_STEPS;
      if (this.ring.windows === 0) { this.ring.first = t; this.ring.part = this.recOwner[hit]?.id ?? null; }
      this.ring.windows++;
      this.ring.last = t;
      if (this.ring.windows === 1) {
        const who = this.ring.part ? ` (first in ${this.ring.part})` : '';
        this.notes.push(diag('W_TRAP_GEAR', `Trapezoidal ringing detected at ${fmtS(t)}${who}: switched to Gear for ${RING_GEAR_STEPS} steps. A stiff node alternates from step to step instead of settling. That is numerical, not the circuit.`,
          'Nothing to do. To always use Gear, set the integration method in Setup (F6).', this.ring.part ? [this.ring.part] : [], [], 'warning', t));
      }
    }
  }

  /** engine.rs States::rotate at an accepted step: q[0] becomes the last accepted charge, c[0] its derivative. */
  private rotateStates() {
    const q0 = this.rec.q, n = q0.length;
    if (n !== this.stC1.length) {
      // the set of states changed (a part rebuilt in place): the present charges are the whole history
      const q = Float64Array.from(q0);
      this.stQ = [q, q.slice(), q.slice()];
      this.stC1 = new Float64Array(n);
      this.npts = 0;
      return;
    }
    // q[3] <- q[2] <- q[1] <- q[0], the oldest buffer taking the new charges
    const [q1, q2, q3] = this.stQ;
    for (let k = 0; k < n; k++) q3[k] = q0[k];
    this.stQ = [q3, q1, q2];
    for (let k = 0; k < n; k++) this.stC1[k] = this.rec.c[k];
  }

  /** The live max step: the circuit step and the parts' own limits (engine.rs effective_max). */
  private maxStepNow(): number {
    let m = Math.min(this._dt, this.msCap);
    for (const d of this.msDevs) { const x = d.maxStep(); if (x > 0 && x < m) m = x; }
    return m;
  }

  /** The next breakpoint after the present time (engine.rs next_breakpoint): a corner of a source or a part's edge. */
  private nextBp(): number {
    const t = this.t, after = t + 1e-15 + Math.abs(t) * 1e-13;
    let b = Infinity;
    for (const d of this.bpDevs) { const x = d.nextBreakpoint(after); if (x < b && x >= after) b = x; }
    return b;
  }

  /** DC operating point at t = 0 (D13; before, every node started at 0 V): a pseudo-transient of backward-Euler steps
   *  from the live step growing tenfold to OP_DT, then at OP_DT until the solution stops moving, with every discrete state
   *  (comparator, 555, logic, PWM, fuse) held. Then as engine.rs op_from: every part takes the state that solution gives
   *  (no clock edges, no heating), and the point is solved again while a state changes, at most 20 rounds; a set of states
   *  seen before is a cycle (an oscillator has no stable DC point): it stops there, the parts back in the states that solution was solved with (W_DC_CYCLE).
   *  Gives false (and leaves the engine as built) when a step does not converge. */
  private operatingPoint(diags: Diag[] = []): boolean {
    const S = this.S;
    if (S === 0) return true;
    const saved = this.devs.map(d => d.save());
    const x0 = this.x.slice();
    const fail = () => {
      this.x.set(x0);
      this.devs.forEach((d, k) => d.restore(saved[k]));
      for (let i = 1; i < this.N; i++) this.v[i] = this.x[i - 1];
      this.linDirty = true;
      this.factorValid = false;
      return false;
    };
    if (!this.dcRetry(diags)) return fail();
    const disc = this.devs.filter(d => DISCRETE.has(d.part.type));
    // engine.rs's cycle signature is the devices' numeric save; a ctrl keeps its state through take_state/give_state, its save is
    // empty, so it is no state of the DC point here either (and a circuit whose discrete parts are all ctrl has no state set
    // to compare). The copies are compared by value (stateCompare.ts): a program's state can hold bigints.
    const sig = () => disc.map(d => (d.part.type === 'ctrl' ? null : copyState(d.save() ?? null)));
    const seen = [sig()];
    const cycle = (who: string[]) => diags.push(diag('W_DC_CYCLE', `${who.join(', ')} keep switching at the DC point: no stable DC state. The point uses the last state.`,
      'Use a transient analysis, or break the feedback loop for DC.', who, [], 'warning', 0));
    // the parts that changed in the last round: any left after 20 rounds have not settled
    let last: string[] = [];
    for (let round = 0; round < 20 && disc.length; round++) {
      const c: Ctx = { S, A: this.A, z: this.z, x: this.x, t: this.t, dt: OP_DT, trap: false, dc: true, ms: this._dt };
      // the states this round's solution was solved with (engine.rs op_from keeps them as the last of `seen`)
      const solvedWith = disc.map(d => d.save());
      const who: string[] = [];
      let unseen = false;
      disc.forEach((d, k) => {
        d.changed = false;
        d.dcAccept(c);
        if (d.changed) { who.push(d.id); if (d.part.type === 'ctrl' || sameState(d.save() ?? null, seen[seen.length - 1][k], unmoved)) unseen = true; }
        d.changed = false;
        if (d.matrixChanged) { d.matrixChanged = false; this.linDirty = true; this.factorValid = false; }
      });
      if (!who.length) { last = []; break; }
      const now = sig();
      // engine.rs op_from: a part can change a state it does not save (a gate driver, a package that holds one), or save a
      // voltage it sampled, which differs in its last digits from round to round (an ADC). The saved states
      // then stay as they were, and that is no cycle: the rounds go on while a part changes
      if (!unseen && seen.some(q => sameState(q, now))) {
        // as engine.rs op_from (HX4-9): the point is the solution of the states before this accept, so the parts go back to
        // them; their pin currents and the transient's start then agree with the node voltages, and JS starts where WASM does
        disc.forEach((d, k) => d.restore(solvedWith[k]));
        cycle(who);
        last = [];
        break;
      }
      const idle = unseen && sameState(seen[seen.length - 1], now, unmoved);
      const before = this.x.slice();
      seen.push(now);
      last = who;
      if (!this.dcRetry(diags)) return fail();
      // some parts report a change at every DC step (a controller, a stepper driver): where no saved state and no voltage moves
      // any more, the point is settled
      if (idle && before.length === this.x.length && before.every((v, k) => unmoved(v, this.x[k]))) { last = []; break; }
    }
    if (last.length) cycle(last);
    this.linDirty = true;
    this.factorValid = false;
    // held parts keep their starting state (their iteration state from the solves stays: it matches the voltages)
    this.devs.forEach((d, k) => { if (OP_HOLD.has(d.part.type)) d.restore(saved[k]); });
    return true;
  }

  /** The DC solve of operatingPoint, and when its pseudo-transient fails, engine.rs dc_solve's gmin stepping: the solve at
   *  OP_DT (a capacitor open, an inductor a short) with a conductance from every net to ground, 10 mS first (raised tenfold
   *  up to 1 S until a solve converges), then lowered by a factor that grows by 1.5 to 10 after each solve and is taken back
   *  and halved (its square root) after a failure, down to the circuit's gmin, and last the solve without it. A UC3843's
   *  reference, which charges its capacitor through a 100 mA current limit, made Newton bounce between the limits in every
   *  step of the ramp and in the plain solve (the limiter's slope is near 0 there); the WASM engine solves it by this
   *  stepping. Only a circuit whose pseudo-transient fails gets here (before, it started at 0 V with W_OP).
   *  When the last solve without the stepping conductance fails, the solution with the circuit's gmin from every net to
   *  ground is kept and that conductance stays on every net, with W_GMIN_SHUNT, as dc_solve_with does (node_shunt; beta
   *  hunt HM1-7: this engine gave up with W_OP and started at 0 V). */
  private dcRetry(diags: Diag[] = []): boolean {
    if (this.dcSolve()) return true;
    const g0 = this.gmin, all0 = this.gminAll, start = this.x.slice(), good = this.x.slice();
    const set = (g: number, all: boolean) => { this.gmin = g; this.gminAll = all; this.linDirty = true; this.factorValid = false; };
    let g = 1e-2, factor = 10, first = true, ok = false;
    for (let tries = 0; tries < 200; tries++) {
      set(Math.max(g, g0), true);
      if (this.dcSolve(OP_DT)) {
        first = false; good.set(this.x);
        if (g <= g0) {
          set(g0, all0); ok = this.dcSolve(OP_DT);
          if (!ok && !all0) {
            // engine.rs: keep the solution with gmin (1e-12 S) from every net to ground (ngspice rshunt), solved once more
            // there so every part's iteration state is the solution's
            this.x.set(good); set(g0, true); ok = this.dcSolve(OP_DT);
            if (ok) {
              diags.push(diag('W_GMIN_SHUNT', `The operating point converged only with ${fmtSiemens(g0)} from every net to ground. Nets held only by open or no-model pins sit near 0 V.`,
                'Give the open nets a DC path: a resistor, or a model for their ICs.', [], [], 'warning', 0));
              return true;
            }
          }
          break;
        }
        g /= factor; factor = Math.min(factor * 1.5, 10);
      } else if (first) {
        g *= 10;
        if (g > 1) break;
        this.x.set(start);
      } else {
        this.x.set(good);
        g *= factor; factor = Math.sqrt(factor);
        if (factor < 1.0001) break;
        g /= factor;
      }
    }
    set(g0, all0);
    if (ok) return true;
    // engine.rs dc_solve_with, after gmin stepping: source stepping, then the pseudo-transient continuation. An OTA whose
    // output current source runs into its 0.8 V compliance tanh behind 1 kOhm made Newton cycle between the two sides of
    // the knee, and gmin stepping stopped at a fold of its path (gmin 4.7e-4 S); the WASM engine solves it by source
    // stepping (before, this engine gave up with W_OP and started at 0 V)
    if (this.sourceStep() || this.ptranStep()) return true;
    this.x.set(start);
    return false;
  }
  /** One DC Newton solve (engine.rs newton in Mode::Dc): a step of the operating point at OP_DT. */
  private dcNewton(): boolean { return this.stepOnce(OP_DT, true) === null; }
  /** engine.rs dc_solve_with, 3: source stepping. Every independent source at srcfact of its value (devices.ts Ctx sf),
   *  from 0, by 0.1 grown 1.5 times after each solve and cut to a quarter after a failure (from the last solution), at most
   *  400 tries, until the whole value. */
  private sourceStep(): boolean {
    this.x.fill(0);
    try {
      this.srcFact = 0;
      if (!this.dcNewton()) return false;
      const good = this.x.slice();
      let f = 0, df = 0.1;
      for (let tries = 1; tries <= 400 && df >= 1e-5; tries++) {
        const fn = Math.min(f + df, 1);
        this.srcFact = fn;
        if (this.dcNewton()) {
          f = fn; good.set(this.x);
          if (f >= 1) return true;
          df *= 1.5;
        } else { this.x.set(good); df *= 0.25; }
      }
      return false;
    } finally { this.srcFact = 1; }
  }
  /** engine.rs dc_solve_with, 4: the pseudo-transient continuation. Every net is tied to the last solution through a
   *  conductance g (from 1 S): a solve cuts it to 0.2 of itself (0.7 when it took 6 iterations or more), a failure goes
   *  back to the last solution with 4 times g (up to 1 kS); below 1 pS the solve without it is the point. */
  private ptranStep(): boolean {
    const g0 = this.gmin, all0 = this.gminAll;
    const set = (g: number, all: boolean) => { this.gmin = g; this.gminAll = all; this.linDirty = true; this.factorValid = false; };
    this.x.fill(0);
    const good = this.x.slice();
    let g = 1;
    try {
      for (let k = 0; k < 600; k++) {
        this.ptranRef = good;
        set(g, true);
        if (this.dcNewton()) {
          good.set(this.x);
          if (g < 1e-12) {
            this.ptranRef = null;
            set(g0, all0);
            return this.dcNewton();
          }
          g *= this.iters < 6 ? 0.2 : 0.7;
        } else {
          this.x.set(good);
          g *= 4;
          if (g > 1e3) break;
        }
      }
      return false;
    } finally { this.ptranRef = null; set(g0, all0); }
  }
  /** Whether a node row of the assembled matrix is below gmin: a net whose only DC "coupling" is the finite-difference
   *  residue of a current source (the `offline` controller's VDD pin behind its bootstrap capacitor has no conductance
   *  there) has no DC path to ground, but its row is not exactly zero and the LU accepts it. engine.rs's DC solve meets
   *  such a net as a singular pivot and falls back to the gmin on every net (W_GMIN_SHUNT); this makes that fallback
   *  happen here too. Rows of nets held by the weak-net gmin, a branch or a real conductance are above it. */
  private dcFloating(): boolean {
    const S = this.S, A = this.A, g = this.gmin;
    for (let r = 0; r < this.N - 1; r++) {
      const o = r * S;
      if (Math.abs(A[o + r]) >= g) continue;
      let m = 0;
      for (let k = 0; k < S; k++) { const v = Math.abs(A[o + k]); if (v > m) { m = v; if (m >= g) break; } }
      if (m < g) return true;
    }
    return false;
  }
  /** The DC solve of operatingPoint: the pseudo-transient with the discrete states held. False when a step fails. */
  private dcSolve(dt0 = Math.min(this._dt, OP_DT)): boolean {
    const S = this.S;
    let dt = dt0, last = this.x.slice(), settled = false, cuts = 0, grow = 10;
    for (let pass = 0; pass < OP_PASSES && !settled; pass++) {
      // a pass that does not converge (a switch closing around a saturated op-amp in a later round) is tried again with
      // an eighth of the step, as a transient step is, at most 12 times; the steps grow by 4 from there instead of 10
      if (this.stepOnce(dt, true)) { if (++cuts > 12) return false; dt /= 8; grow = 4; pass--; continue; }
      // a converged pass that leaves a net with no conductance at all is not a solved DC point: report the solve as
      // failed, so dcRetry takes the gmin-stepping path (and keeps the gmin on every net, as engine.rs does)
      if (this.dcFloating()) return false;
      let moved = 0;
      for (let k = 0; k < S; k++) moved = Math.max(moved, Math.abs(this.x[k] - last[k]) / (1e-6 + 1e-6 * Math.abs(this.x[k])));
      last.set(this.x);
      settled = dt >= OP_DT && moved <= 1;
      dt = Math.min(dt * grow, OP_DT);
    }
    return true;
  }

  edit(doc: BscDoc): Diag[] {
    // keep node voltages by grid point and device state by part id
    const pointV = new Map<string, number>();
    if (this.topo) for (const [k, n] of this.topo.netOf) pointV.set(k, n < this.N ? this.v[n] : 0);
    const state = new Map<string, any>();
    for (const d of this.devs) state.set(d.id + '|' + d.part.type + d.stateTag, d.save());
    // live.rs edit: internal unknowns and branch currents by owner part id and order, nodes and branch currents counted
    // apart (beta hunt HM1: a tline rebuilt as a lossy line seeded its waves from branch currents of 0 A)
    const unk = new Map<string, { nodes: number[]; brs: number[] }>();
    for (const d of this.devs) {
      const nodes = d.internal.map(n => (n > 0 && n < this.N ? this.v[n] : 0));
      const brs: number[] = [];
      if (d.br >= 0) for (let k = 0; k < d.nBranch; k++) brs.push(this.x[d.br + k] ?? 0);
      if (nodes.length || brs.length) unk.set(d.id, { nodes, brs });
    }
    const r = this.build(doc, { pointV, state, unk });
    this.startTran();
    this.startDigital();
    return r;
  }

  // ------------------------------------------------------------ logic analyzer and MCU debugger (live.rs)
  /** the parts' digital channels and their edges (j2/digital.ts) */
  private dig: DigitalLog | null = null;
  /** the MCUs whose debugger is armed (live.rs dbg): checked after every step */
  private dbgDevs: Dev[] = [];
  /** after a load or an edit: the channels of the new parts, every value at the present time; no MCU is armed (the live
   *  core gives the breakpoints again, engine/mcuDebugCore.ts apply) */
  private startDigital() { this.dig = new DigitalLog(this.devs); this.dig.record(this.t); this.dbgDevs = []; }
  /** Logic-analyzer channels: [{ name: "U3.q0", width, part }], index = channel id, fixed until load / edit. */
  digitalChannels(): { name: string; width: number; part: string }[] { return this.dig ? this.dig.names.map(c => ({ ...c })) : []; }
  /** Digital edges since the last call (the first call after load / edit has every channel's value): NaN = unknown. */
  takeDigital(): { t: ArrayLike<number>; ch: ArrayLike<number>; value: ArrayLike<number> } { return this.dig ? this.dig.take() : { t: [], ch: [], value: [] }; }
  hasDigital() { return true; }
  hasDebug() { return true; }
  /** live.rs Live::debug: a debugger command for an MCU running the MCU language and its state. A resumed program runs the
   *  rest of the present instant at once; its pin changes restart the integration as a change in a step does. Throws an
   *  Error with diags for a part that is not there or has no program to debug. */
  debug(part: string, cmd: DbgCmd): DbgState {
    const idx = this.doc ? this.doc.parts.findIndex(p => p.id === part) : -1;
    const fail = (m: string, f: string): never => { throw Object.assign(new Error(m), { diags: [diag('E_PARAM', m, f, idx >= 0 ? [part] : [])] }); };
    if (idx < 0) fail(`There is no part ${part}.`, 'Pick an existing part id.');
    const d = this.devOfPart[idx];
    const fn = d ? (d as unknown as { debug?: (c: DbgCmd, x: Ctx) => [DbgState, boolean] | null }).debug : undefined;
    const r = d && typeof fn === 'function' ? fn.call(d, cmd, this.ctx()) : null;
    if (!d || !r) return fail(`${part} has no program to debug.`, 'Debug an MCU part that runs the MCU language.');
    const [state, changed] = r;
    this.dbgDevs = this.dbgDevs.filter(x => x !== d);
    if (state.armed) this.dbgDevs.push(d);
    this.afterDeviceChange(changed);
    return state;
  }
  /** The first armed MCU whose program is halted (at a breakpoint or after a step), or "". */
  debugHalted(): string {
    for (const d of this.dbgDevs) if ((d as unknown as { isHalted?: () => boolean }).isHalted?.()) return d.id;
    return '';
  }
  /** engine.rs after_device_change: the parts' diagnostics, Console lines and digital values, and when a state changed
   *  the restart a change in a step makes (order 1, no truncation check on its first point, a short next step) */
  private afterDeviceChange(changed: boolean) {
    for (const d of this.talkDevs) for (const e of (d as Talker).takeDiags!()) this.notes.push(diag(e.code, e.message, e.fix, [d.id], [], e.severity || 'warning', e.time ?? this.t));
    for (const d of this.logDevs) for (const l of (d as Talker).takeLog!()) if (this.logBuf.length < 10000) this.logBuf.push({ t: this.t, part: d.id, text: l.text });
    this.dig?.record(this.t);
    if (!changed) return;
    this.order1 = true;
    this.npts = 0;
    let hn = this.hNext;
    const nb = this.nextBp();
    if (isFinite(nb)) hn = Math.max(Math.min(hn, 0.1 * (nb - this.t)), Math.min(EVENT_TOL, nb - this.t));
    this.hNext = Math.max(hn, this.delmin);
  }

  dt() { return this._dt; }
  /** Fixed step of this engine (the linear matrix is rebuilt for the new step on the next advance). */
  setDt(dt: number) {
    if (!(dt > 0)) return;
    this._dt = dt;
    // live.rs set_dt: before the first step the first step is taken from this max step (start_tran), after that only the
    // limit changes (set_max_step)
    if (this.steps === 0) { this.startTran(); return; }
    const ms = this.maxStepNow();
    this.hNext = Math.min(this.hNext || dt, ms);
    this.delmin = isFinite(ms) ? Math.min(1e-11 * ms, LTE_OPTS.hmin) : LTE_OPTS.hmin;
  }
  runnable() { return this.ok; }

  private build(doc0: BscDoc, prev: { pointV: Map<string, number>; state: Map<string, any>; unk?: Map<string, { nodes: number[]; brs: number[] }> } | null): Diag[] {
    // a power flag with a voltage is a source to ground (powerSource.ts): this engine builds from the document with them added
    const doc = withPowerSources(doc0);
    this.doc = doc;
    this._dt = doc.sim && doc.sim.dt && doc.sim.dt > 0 ? doc.sim.dt : 20e-6;
    // the Setup's integration method, as Simulate takes it: trap (default), gear (BDF2) or be (backward Euler only)
    const method = setupMethod(doc);
    this.trap = method !== 'be';
    this.gear2 = method === 'gear';
    const topo = this.topo = buildTopology(doc);
    const diags: Diag[] = [];
    const parts = doc.parts;
    for (const c of powerConflicts(doc0)) {
      diags.push(diag('E_PARAM', `The power flags of net ${c.net} give it two voltages: ${formatFlagVoltage(c.a.v)} at (${c.a.at[0]}, ${c.a.at[1]}) and ${formatFlagVoltage(c.b.v)} at (${c.b.at[0]}, ${c.b.at[1]}).`,
        `Give every flag of ${c.net} the same voltage, or rename one of them.`, [], [c.a.at, c.b.at]));
    }

    // devices
    this.devs = [];
    this.devOfPart = [];
    let N = topo.nNets;
    const unsupported = new Map<string, string[]>();
    const isoSeen = new Set<string>();
    // r_iso / c_iso of a domain: from the first of its symbols that sets each, as bs-engine (circuit.rs mark_iso_barriers)
    const isoVal = (dom: string, k: string) => parts.find(q => q.type === 'gnd' && gndDomain(q.p) === dom && q.p?.[k] != null)?.p?.[k];
    parts.forEach((p, i) => {
      // a bypassed part is not simulated (editor/bypass.ts): open leaves it out, a short is a wire in the topology already
      const by = bypassOf(p);
      if (by && p.type !== 'gnd' && (by === 'open' || p.pins.length === 2)) { this.devOfPart.push(null); return; }
      // one symbol per isolated ground domain carries the barrier (unless the domain is wired to the main ground)
      const dom = p.type === 'gnd' ? gndDomain(p.p) : '';
      const C = dom && !isoSeen.has(dom) && topo.pinNets[i][0] !== 0 ? (isoSeen.add(dom), IsoGnd) : J2_OVERRIDE[p.type] ?? J6_OVERRIDE[p.type] ?? DEVICES[p.type] ?? J2_DEVICES[p.type] ?? J1_DEVICES[p.type] ?? J4_DEVICES[p.type] ?? J6_DEVICES[p.type];
      if (C === IsoGnd) p = { ...p, p: { ...p.p, r_iso: isoVal(dom, 'r_iso'), c_iso: isoVal(dom, 'c_iso') } };
      if (!C) {
        this.devOfPart.push(null);
        if (p.type !== 'gnd') { const l = unsupported.get(p.type) || []; l.push(p.id); unsupported.set(p.type, l); }
        return;
      }
      const d = new C(p, topo.pinNets[i]);
      const errs = d.init();
      for (const e of errs) diags.push(diag('E_PARAM', e, `Set a valid value for ${p.id} in the inspector.`, [p.id], p.pins.slice(0, 1)));
      for (const e of d.loadDiags) diags.push(diag(e.code, e.message, e.fix, [p.id], [], e.severity || 'error'));
      this.devs.push(d);
      this.devOfPart.push(d);
    });
    for (const [type, ids] of unsupported) {
      // the MCU language (pins by name, PWM, ADC, timers, buses) runs only in the Rust engine: it is not ported to this fallback
      if (type === 'mcu') {
        diags.push(diag('E_MODEL', `The code of ${ids.join(', ')} runs only in the WASM engine. ${ids.length > 1 ? 'They are' : 'It is'} left open here.`,
          'Rebuild ui/src/engine/wasm/pkg with scripts/build-wasm.ps1, or run Simulate in the desktop app.', ids, [], 'warning'));
        continue;
      }
      diags.push(diag('E_MODEL', `The JS live engine has no model for type "${type}" (${ids.join(', ')}), so ${ids.length > 1 ? 'they are' : 'it is'} left open.`,
        'Use the WASM engine or Simulate for this part type.', ids, [], 'warning'));
    }
    // internal nodes then branch rows
    for (const d of this.devs) { d.internal = []; for (let k = 0; k < d.nInternal; k++) d.internal.push(N++); }
    this.N = N;
    let br = N - 1;
    for (const d of this.devs) { if (d.nBranch) { d.br = br; br += d.nBranch; } }
    this.S = br;

    this.precheck(diags);

    const S = this.S;
    this.Alin = new Float64Array(S * S);
    this.A = new Float64Array(S * S);
    this.z = new Float64Array(S);
    this.x = new Float64Array(S);
    this.xPrev = new Float64Array(S);
    this.v = new Float64Array(N);
    this.hasPerStep = this.devs.some(d => d.perStep);
    this.hasNL = this.devs.some(d => d.nl);
    this.hasIter = this.devs.some(d => d.iter || d.nl);
    this.rustDevs = this.devs.filter(d => d.rust);
    // the parts that raise warnings while they run (an MCU's W_MCU_BUS) or write Console lines (its print)
    this.talkDevs = this.devs.filter(d => typeof (d as Talker).takeDiags === 'function');
    this.logDevs = this.devs.filter(d => typeof (d as Talker).takeLog === 'function');
    // the parts a frame asks for extras: an own extra(), or a junction temperature (heat())
    this.extraDevs = this.devs.filter(d => d.hasExtra || d.part.type === 'reg' || d.part.type === 'vref' || d.part.type === 'opamp');
    this.oldDevs = this.devs.filter(d => (d.iter || d.nl) && !d.rust);
    this.zDevs = this.devs.filter(d => owns(d, 'stampZ'));
    this.nlDevs = this.devs.filter(d => owns(d, 'stampNL'));
    this.evDevs = this.devs.filter(d => owns(d, 'event'));
    this.msDevs = this.devs.filter(d => owns(d, 'maxStep'));
    this.bpDevs = this.devs.filter(d => owns(d, 'nextBreakpoint'));
    this.lteIdx = this.devs.flatMap((d, k) => (owns(d, 'lte') ? [k] : []));
    this.solDevs = this.devs.filter(d => owns(d, 'lte') && owns(d, 'stampNL'));
    this.heatDev = this.devs.map(d => HEAT_TYPES.has(d.part.type));
    this.linDirty = true;
    this.factorValid = false;
    this.pinZero = parts.map(p => p.pins.map(() => 0));

    if (prev) {
      for (const [k, n] of topo.netOf) { const pv = prev.pointV.get(k); if (pv !== undefined && n > 0) this.x[n - 1] = pv; }
      if (prev.unk) for (const d of this.devs) {
        const u = prev.unk.get(d.id);
        if (!u) continue;
        d.internal.forEach((n, k) => { if (k < u.nodes.length && n > 0) this.x[n - 1] = u.nodes[k]; });
        if (d.br >= 0) for (let k = 0; k < d.nBranch && k < u.brs.length; k++) this.x[d.br + k] = u.brs[k];
      }
      for (let i = 1; i < N; i++) this.v[i] = this.x[i - 1];
      // engine.rs init_from: one load in DC mode records every part's charges and fluxes (a tline's waves) at the kept
      // voltages and currents, before the saved states go back. A capacitor added while running (or one renamed) started
      // empty on a charged net and pulled it down (beta hunt HM1: 0.33 V to 0.011 V in 20 us; WASM keeps 0.343 V). The
      // parts with a discrete state keep their own, as in the WASM engine (no accept there).
      // The load goes into scratch arrays (it wires the parts that number their elements at the first stamp); a part that
      // cannot take it keeps the state it was built with, as before.
      if (S > 0) {
        const c: Ctx = { S, A: new Float64Array(S * S), z: new Float64Array(S), x: this.x, t: this.t, dt: OP_DT, trap: false, dc: true, ms: this._dt };
        for (const d of this.devs) {
          if (DISCRETE.has(d.part.type) || OP_HOLD.has(d.part.type)) continue;
          try { d.stampA(c); if (d.nl) d.stampNL(c); d.stampZ(c); d.accept(c); } catch { /* the part's own start state stays */ }
          d.changed = false;
          d.matrixChanged = false;
        }
      }
      for (const d of this.devs) { const s = prev.state.get(d.id + '|' + d.part.type + d.stateTag); if (s !== undefined) d.restore(s); }
    }
    this.ok = !diags.some(d => d.severity === 'error');
    return diags;
  }

  private precheck(diags: Diag[]) {
    const { doc, topo } = this;
    const parts = doc.parts;
    const nonGnd = parts.filter(p => p.type !== 'gnd');
    if (nonGnd.length && !topo.hasGround) {
      diags.push(diag('E_NO_GROUND', 'The circuit has no ground part, so no voltage has a reference.', 'Place a ground (G) on the negative side of the main supply.'));
    }
    // unconnected pins (grouped per part)
    const open = new Map<string, { pins: number[]; at: Pt[] }>();
    for (const o of topo.openPins) {
      const e = open.get(o.part) || { pins: [], at: [] };
      e.pins.push(o.pin + 1); e.at.push(o.at); open.set(o.part, e);
    }
    for (const [id, e] of open) {
      diags.push(diag('E_UNCONNECTED_PIN', `${id} pin${e.pins.length > 1 ? 's' : ''} ${e.pins.join(', ')} touch${e.pins.length > 1 ? '' : 'es'} nothing.`,
        `Draw a wire from ${id} pin ${e.pins[0]} to the circuit, or delete ${id}.`, [id], e.at, 'warning'));
    }
    // voltage source short / loop (sources and inductors)
    const par = new Map<number, number>();
    const f = (a: number): number => { while ((par.get(a) ?? a) !== a) a = par.get(a)!; return a; };
    const loopMembers: string[] = [];
    parts.forEach((p, i) => {
      const isV = VSRC_TYPES.has(p.type), isL = p.type === 'ind' || p.type === 'battery';
      if (!isV && !isL) return;
      const [a, b] = topo.pinNets[i];
      if (a === undefined || b === undefined) return;
      if (a === b && isV) {
        diags.push(diag('E_VSRC_SHORT', `${p.id} has both pins on the same net (${describeNet(topo, a)}), so its voltage is shorted.`,
          `Move one end of ${p.id} or remove the wire that shorts it.`, [p.id], p.pins.slice(0, 2)));
        return;
      }
      const ra = f(a), rb = f(b);
      loopMembers.push(p.id);
      if (ra === rb) {
        const others = loopMembers.filter(x => x !== p.id);
        diags.push(diag('E_VSRC_LOOP', `${p.id} closes a loop made only of voltage sources and inductors (with ${others.slice(0, 4).join(', ') || 'itself'}).`,
          `Add a small series resistance, about 10 mΩ, in the loop, or remove ${p.id}.`, [p.id, ...others.slice(0, 4)], p.pins.slice(0, 2)));
      } else par.set(ra, rb);
    });
    // floating nets: union over DC-conducting pin groups
    const fp = new Map<number, number>();
    const ff = (a: number): number => { while ((fp.get(a) ?? a) !== a) a = fp.get(a)!; return a; };
    const fu = (a: number, b: number) => { const ra = ff(a), rb = ff(b); if (ra !== rb) fp.set(ra, rb); };
    const pinCount = new Array(topo.nNets).fill(0);
    parts.forEach((p, i) => {
      topo.pinNets[i].forEach(n => { if (p.type !== 'gnd') pinCount[n]++; });
      for (const g of j2DcGroups(p) ?? j1DcGroups(p) ?? j4DcGroups(p) ?? j6DcGroups(p) ?? dcGroups(p)) {
        const nets = g.map(k => (k < 0 ? 0 : topo.pinNets[i][k])).filter(n => n !== undefined);
        for (let k = 1; k < nets.length; k++) fu(nets[0], nets[k]);
      }
    });
    // engine.rs weak_nets: the nets with no DC path to ground through the parts' conducting groups get gmin to ground (so the
    // matrix stays regular), the others none. A part this engine leaves open (no model) joins nothing here: its nets get
    // gmin as every node did before
    const wp = new Map<number, number>();
    const wf = (a: number): number => { while ((wp.get(a) ?? a) !== a) a = wp.get(a)!; return a; };
    parts.forEach((p, i) => {
      const d = this.devOfPart[i];
      if (p.type !== 'gnd' && (!d || d.open)) return;
      for (const g of j2DcGroups(p) ?? j1DcGroups(p) ?? j4DcGroups(p) ?? j6DcGroups(p) ?? dcGroups(p)) {
        const nets = g.map(k => (k < 0 ? 0 : topo.pinNets[i][k])).filter(n => n !== undefined);
        for (let k = 1; k < nets.length; k++) { const ra = wf(nets[0]), rb = wf(nets[k]); if (ra !== rb) wp.set(ra, rb); }
      }
    });
    this.weak = [];
    for (let n = 1; n < topo.nNets; n++) if (wf(n) !== wf(0)) this.weak.push(n);
    if (topo.hasGround) {
      const reported = new Set<number>();
      const g0 = ff(0);
      for (let n = 1; n < topo.nNets; n++) {
        if (pinCount[n] < 2) continue; // a lone pin is E_UNCONNECTED_PIN
        const r = ff(n);
        if (r === g0 || reported.has(r)) continue;
        reported.add(r);
        const ids = new Set<string>(), at: Pt[] = [];
        parts.forEach((p, i) => topo.pinNets[i].forEach((pn, j) => { if (pn === n) { ids.add(p.id); at.push(p.pins[j]); } }));
        const first = [...ids][0];
        // checks.rs check_floating: isolated grounds / shields and nets held only by open or no-model pins (connectors, boxes
        // without a model, switches) are normal on imported boards: a warning, gmin ties them to ground and the rest runs
        const benign = Array.from({ length: topo.nNets - 1 }, (_, k) => k + 1).some(m => ff(m) === r && (/GND|SHIELD|EARTH/.test((topo.netNames.get(m) ?? '').toUpperCase())
          || parts.some((p, i) => PASSTHROUGH.has(p.type) && topo.pinNets[i].includes(m))));
        diags.push(diag(benign ? 'W_FLOATING_NET' : 'E_FLOATING_NET', `${describeNet(topo, n)} has no DC path to ground.${benign ? ' It is held at 0 V by gmin (1e-12 S).' : ''}`,
          `Add a resistor from this net to ground${first ? ' or connect ' + first + ' to the circuit' : ''}.`, [...ids], at.slice(0, 6), benign ? 'warning' : 'error'));
      }
    }
    // current source with an open path
    parts.forEach((p, i) => {
      if (!ISRC_TYPES.has(p.type) || p.type === 'vccs') return;
      const [a, b] = topo.pinNets[i];
      if (a === b) return;
      for (const n of [a, b]) {
        if (n !== undefined && pinCount[n] < 2 && n !== 0) {
          diags.push(diag('E_ISRC_OPEN', `${p.id} has no path for its current: pin ${n === a ? 1 : 2} connects to nothing.`,
            `Connect both pins of ${p.id} to the circuit.`, [p.id], p.pins.slice(0, 2)));
          break;
        }
      }
    });
  }

  /** live.rs send_text: text typed into the Console for a part (a USB-UART bridge sends it on TXD, j6/chipx.ts textIn) */
  sendText(id: string, text: string): Diag | null {
    const idx = this.doc.parts.findIndex(p => p.id === id);
    if (idx < 0) return diag('E_PARAM', `There is no part ${id}.`, 'Pick an existing part id.');
    const d = this.devOfPart[idx] as (Dev & { textIn?: (s: string) => boolean }) | null;
    if (d && typeof d.textIn === 'function' && d.textIn(text)) return null;
    return diag('E_PARAM', `${id} does not take text from the Console.`, 'Send text to a USB-UART bridge (chip, variant usb_uart).', [id]);
  }

  setParam(id: string, key: string, value: unknown): Diag | null {
    const idx = this.doc.parts.findIndex(p => p.id === id);
    if (idx < 0) return diag('E_PARAM', `No part named ${id} in the circuit.`, 'Check the part id.', [], []);
    const part = this.doc.parts[idx];
    const d = this.devOfPart[idx];
    // keep our doc copy in sync (the editor sends a new doc on topology edits only)
    const np = { ...(part.p || {}), [key]: value };
    const newPart = { ...part, p: np };
    if (key === 'variant') { delete np.variant; (newPart as any).variant = value; }
    this.doc = { ...this.doc, parts: this.doc.parts.map((p, i) => (i === idx ? newPart : p)) };
    // an isolated ground's r_iso / c_iso are its domain's, carried by the domain's first symbol: rebuild (state kept)
    if (part.type === 'gnd') return this.edit(this.doc).find(x => x.severity === 'error') ?? null;
    // a variant picks the model (wasm.ts setParam reloads through edit for it), and tline.rs TLine has no update: every
    // tline value rebuilds it there, so an ideal line set to a geometry, or given r, g or nseg, becomes tline.ts's lossy
    // line (beta hunt HM1: it kept the ideal model, left open with E_MODEL "no model for a coax")
    if (key === 'variant' || part.type === 'tline') return this.edit(this.doc).find(x => x.severity === 'error') ?? null;
    // a datasheet key of a resistor, capacitor or inductor can switch its model or add nodes and branches: rebuild too
    if ((part.type === 'vcvs' || part.type === 'vccs') && ['vmin', 'vmax', 'imin', 'imax'].includes(key)) return this.edit(this.doc).find(x => x.severity === 'error') ?? null;
    if (PASSIVE_TYPES.has(part.type) && PASSIVE_STRUCT_KEYS.has(key)) return this.edit(this.doc).find(x => x.severity === 'error') ?? null;
    // loss_model picks the model of a MOSFET, IGBT or diode (devices/mod.rs needs_rebuild)
    if (key === 'loss_model') return this.edit(this.doc).find(x => x.severity === 'error') ?? null;
    // an op-amp's second pole (pm) or input capacitors (cin) add nodes: rebuild (ics.rs Opamp::update refuses them in place)
    if (part.type === 'opamp' && (key === 'pm' || key === 'fp2' || key === 'fz2' || key === 'cin')) return this.edit(this.doc).find(x => x.severity === 'error') ?? null;
    if (!d) return null;
    if ((key === 'freq' || key === 'period') && typeof value === 'number') (d as unknown as { retune?: (k: string, v: number, t: number) => void }).retune?.(key, value, this.t);
    d.part = newPart;
    const same = part.p?.[key] === value;
    const errs = d.init();
    // a value that adds or removes an internal node (an ESR, a MOSFET's RD or RS) needs new rows: rebuild, state kept
    if (d.nInternal !== d.internal.length) return this.edit(this.doc).find(x => x.severity === 'error') ?? null;
    this.linDirty = true;
    this.factorValid = false;
    // live.rs set_param: a value set outright is a new circuit from here, the integration starts again with a short step
    // (engine.rs restart_step: order 1, no truncation check on the first point, min(max step / 10, a tenth of the gap to the
    // next breakpoint) / 10)
    if (!same) {
      this.order1 = true; this.npts = 0;
      const ms = this.maxStepNow(), nb = this.nextBp(), gap = isFinite(nb) ? nb - this.t : Infinity;
      const delta = Math.min((isFinite(ms) ? ms : 1e-6) / 10, 0.1 * gap) / 10;
      this.hNext = Math.max(Math.min(this.hNext, delta), this.delmin);
    }
    if (errs.length) return diag('E_PARAM', errs[0], `Set a valid value for ${id}.${key}.`, [id], part.pins.slice(0, 1));
    if (d.loadDiags.length) { const e = d.loadDiags[0]; return diag(e.code, e.message, e.fix, [id], [], e.severity || 'error'); }
    return null;
  }

  private ctx(): Ctx { return { S: this.S, A: this.A, z: this.z, x: this.x, t: this.t, dt: this._dt, trap: this.trap }; }

  /** One step of iterative refinement of the solve in x (engine.rs newton): r = z - A x, x += A^-1 r. Returns the noise,
   *  the largest correction against its tolerance (reltol |x| + vntol for a voltage, abstol for a current), at most 1e3. */
  private refine(): number {
    const S = this.S, A = this.A, x = this.x, z = this.z, r = this.rbuf.length === S ? this.rbuf : (this.rbuf = new Float64Array(S)), d = this.dbuf.length === S ? this.dbuf : (this.dbuf = new Float64Array(S));
    this.lu.residual(A, x, z, r);
    this.lu.solve(r, d);
    const nodes = this.N - 1, o = LTE_OPTS;
    let nz = 1;
    for (let k = 0; k < S; k++) {
      x[k] += d[k];
      const tk = o.reltol * Math.abs(x[k]) + (k >= nodes ? o.abstol : 1e-6);
      const q = Math.abs(d[k]) / tk;
      if (q > nz) nz = q;
    }
    return Math.min(nz, 1e3);
  }
  /** engine.rs kcl_floor: 64 eps times the largest row sum of |A_rk x_k| at the new solution, the round-off floor of the
   *  branch currents and the parts' current tests */
  private kclFloor(): number {
    return 64 * Number.EPSILON * this.lu.rowAbsMax(this.A, this.x);
  }
  /** the parts with their own stampZ, stampNL, event, maxStep, nextBreakpoint, lte (the indices), in part order, and
   *  whether heat() gives a part a temperature */
  private zDevs: Dev[] = []; private nlDevs: Dev[] = []; private evDevs: Dev[] = []; private msDevs: Dev[] = []; private bpDevs: Dev[] = [];
  private lteIdx: number[] = []; private heatDev: boolean[] = [];
  /** the parts on engine.rs newton's device interface (limitLoad, converged) and the others with update() */
  private rustDevs: Dev[] = [];
  private extraDevs: Dev[] = [];
  /** the nonlinear parts that own integration states: loaded once more at a converged transient solution (engine.rs
   *  load_states_at_solution), into the scratch matrix solA */
  private solDevs: Dev[] = [];
  private solA = new Float64Array(0);
  private solZ = new Float64Array(0);
  private oldDevs: Dev[] = [];
  private rbuf = new Float64Array(0);
  /** work buffers of stepOnce (the matrix without the nonlinear stamps, the two iterates before the solve) */
  private baseBuf = new Float64Array(0);
  private xgBuf = new Float64Array(0);
  private xoldBuf = new Float64Array(0);
  private dbuf = new Float64Array(0);
  /** the noise of the last solve (engine.rs solve_noise): it widens the truncation tolerance */
  private solveNoise = 1;

  private buildLinear(c: Ctx, dt: number) {
    const S = this.S, A = this.Alin;
    A.fill(0);
    const cc: Ctx = { ...c, A, dt };
    // the stamp guard of the LU (devices.ts guardOn): whether this matrix is zero outside the LU's pattern of A, known
    // from the stamps (once the LU has a pattern for this size); the gmin goes on the diagonal, checked here
    const lu = this.lu, ready = lu.S === S && lu.ready(), mask = ready ? lu.mask : null;
    let hit = false;
    // gmin on the weak nets only (engine.rs weak_h); the rescue gmin of a first step too near singular on every node
    if (this.gminAll) for (let r = 0; r < this.N - 1; r++) { A[r * S + r] += this.gmin; if (mask && mask[r * S + r] === 1 && A[r * S + r] !== 0) hit = true; }
    else for (const n of this.weak) { const i = (n - 1) * S + n - 1; A[i] += this.gmin; if (mask && mask[i] === 1 && A[i] !== 0) hit = true; }
    guardOn(mask);
    for (const d of this.devs) if (!d.perStep) d.stampA(cc);
    if (guardOff()) hit = true;
    this.alinZero = ready && !hit ? lu.epoch : -1;
    this.linDirty = false;
  }
  /** the LU epoch in which Alin was found zero outside the LU's pattern of A (by the stamp guard), else -1 */
  private alinZero = -1;

  /** One step of size dt. Returns null on success or the worst device on Newton failure. `op`: a step of the operating
   *  point (operatingPoint): backward Euler at the present time, which does not move, held parts not accepted. */
  private stepOnce(dt: number, op = false, be = false, locate = false, judge: ((c: Ctx, ev: boolean) => boolean) | null = null, iterMax = 0, gear?: [number, number, number]): { dev: Dev | null; singular: number; event?: boolean; lte?: boolean } | null {
    const S = this.S;
    if (S === 0) { if (!op) this.t += dt; return null; }
    const t = op ? this.t : this.t + dt;
    const g = op ? undefined : gear;
    const trap = op || be || g ? false : this.trap;
    const c: Ctx = { S, A: this.A, z: this.z, x: this.x, t, dt, trap, gear: g, dc: op, ms: this._dt, xp: this.xPrev, tp: this.t, sf: this.srcFact };
    const ga = g ? g[0] : 0;
    if (this.linDirty || dt !== (this as any)._linDt || trap !== (this as any)._linTrap || ga !== (this as any)._linGear) { this.buildLinear(c, dt); (this as any)._linDt = dt; (this as any)._linTrap = trap; (this as any)._linGear = ga; this.factorValid = false; }
    this.xPrev.set(this.x);
    // the iteration state of the nonlinear parts (junction voltages): a step that fails starts the next try from where the
    // last accepted step left them, not from the failed iteration's last guess (D14)
    const held = this.hasIter ? this.devs.map(d => (d.iter || d.nl ? d.snap() : undefined)) : null;
    const back = () => { this.x.set(this.xPrev); if (held) this.devs.forEach((d, k) => { if (held[k] !== undefined) d.unsnap(held[k]); }); };
    // the matrix is zero outside the LU's pattern of A when Alin is (in this LU epoch) and no stamp since left a nonzero
    // there (devices.ts guardOn): the LU then leaves out its check of those positions (the same factors, solve and bits)
    const lu = this.lu;
    let zero = this.alinZero >= 0 && this.alinZero === lu.epoch && lu.ready();
    const buildA = () => {
      this.A.set(this.Alin);
      if (this.hasPerStep) {
        guardOn(zero ? lu.mask : null);
        for (const d of this.devs) if (d.perStep) d.stampA(c);
        if (guardOff()) zero = false;
      }
    };
    let baseA: Float64Array | null = null;
    if (!this.hasNL) {
      if (!this.factorValid || this.hasPerStep) {
        buildA();
        if (!this.lu.factor(this.A, S, zero)) return { dev: null, singular: this.lu.failCol };
        this.factorValid = !this.hasPerStep;
      }
    } else {
      buildA();
      if (this.baseBuf.length !== this.A.length) this.baseBuf = new Float64Array(this.A.length);
      baseA = this.baseBuf; baseA.set(this.A);
    }
    let iter = 0, conv = false, worst: Dev | null = null;
    const maxIter = iterMax > 0 ? iterMax : op ? OP_ITER : this.itl;
    // engine.rs newton: a transient solve at the default limit gets more iterations while it is still walking one way, up
    // to 5 times as many (a limit the doctor raised is kept as it is)
    let limit = maxIter;
    const hard = !op && iterMax === 0 && maxIter === MAX_ITER ? 5 * MAX_ITER : maxIter;
    // the two iterates before this solve (engine.rs newton: the damping of a 2-cycle)
    if (this.xgBuf.length !== S) { this.xgBuf = new Float64Array(S); this.xoldBuf = new Float64Array(S); }
    const xg = this.xgBuf, xold = this.xoldBuf;
    xg.set(this.x);
    // engine.rs newton: tiny steps make capacitor conductances (C/h) dwarf the rest, so from the third iteration on (or when
    // ag0 times the live step exceeds 1e4) one step of iterative refinement keeps the solve exact; the size of its
    // correction against the tolerance is the solve's noise, which widens the truncation tolerance (solve_noise)
    const ag = g ? g[0] : trap ? 2 / dt : 1 / dt;
    const refineAlways = !op && isFinite(this._dt) && ag * this._dt > 1e4;
    this.solveNoise = 1;
    const rd = this.rustDevs, od = this.oldDevs, nodes = this.N - 1, o = LTE_OPTS;
    for (; iter < hard; iter++) {
      if (iter >= limit) break;
      xold.set(xg); xg.set(this.x);
      // engine.rs newton: every part's load limits the solution against its last load (noncon when a junction was limited);
      // the first iteration of a transient point takes the solution as it is (pred)
      let noncon = false;
      const pred = !op && iter === 0;
      if (iter > 0 || pred) for (const d of rd) if (d.limitLoad(c, pred)) noncon = true;
      this.z.fill(0);
      if (baseA) {
        this.A.set(baseA);
        // the pattern may have grown in the last factorization: its mask now (a smaller set, still zero in baseA)
        const z = zero && lu.ready();
        guardOn(z ? lu.mask : null);
        for (const d of this.nlDevs) if (d.nl) d.stampNL(c);
        const hit = guardOff();
        if (!this.lu.factor(this.A, S, z && !hit)) { back(); return { dev: null, singular: this.lu.failCol }; }
      }
      for (const d of this.zDevs) d.stampZ(c);
      // engine.rs newton (ptran_ref): the pseudo-transient continuation ties every net to the last solution through the
      // stepping conductance (gmin on every net, buildLinear)
      const pr = this.ptranRef;
      if (pr && this.gminAll) for (let r = 0; r < nodes; r++) this.z[r] += this.gmin * pr[r];
      this.lu.solve(this.z, this.x);
      const refined = !op && (iter >= 2 || refineAlways);
      if (refined) this.solveNoise = this.refine();
      else this.solveNoise = 1;
      if (!this.hasIter) { conv = true; break; }
      // engine.rs newton: converged when no part limited, from the second iteration on, every unknown within reltol of the
      // larger of its new and old value plus vntol (a voltage) or abstol (a current), plus from the fourth iteration the
      // round-off of the refined solve (4 |correction|); a transient branch current also passes within the round-off floor
      // of the KCL rows
      conv = !noncon && iter > 0;
      let curFloor = -1;
      if (conv) {
        const x = this.x, rr = this.dbuf, noisy = refined && iter >= 3;
        for (let k = 0; k < S; k++) {
          const xn = x[k], xo = xg[k], cur = k >= nodes;
          const tol = o.reltol * Math.max(Math.abs(xn), Math.abs(xo)) + (cur ? o.abstol : VNTOL) + (noisy ? 4 * Math.abs(rr[k]) : 0);
          const d = Math.abs(xn - xo);
          if (d > tol) {
            if (cur && !op) { if (curFloor < 0) curFloor = this.kclFloor(); if (d > curFloor) { conv = false; break; } }
            else { conv = false; break; }
          }
        }
      }
      let maxd = 0;
      for (const d of od) {
        const ch = d.update(c);
        if (ch > 0) { conv = false; if (ch > maxd) { maxd = ch; worst = d; } }
      }
      if (!conv && maxd === 0) for (const d of rd) { const m = d.moved(c, xg); if (m > maxd) { maxd = m; worst = d; } }
      // engine.rs newton: a transient solve not converged after 8 iterations that reverses direction is caught in a 2-cycle
      // between two linearisations: take half of the update, which breaks the cycle (the parts take the halved point)
      let rev = false;
      if (!conv && (iter >= 8 || iter + 1 >= limit)) {
        let r = 0;
        for (let k = 0; k < S; k++) r += (this.x[k] - xg[k]) * (xg[k] - xold[k]);
        rev = r < 0;
      }
      if (iter >= 8 && rev) {
        for (let k = 0; k < S; k++) this.x[k] = 0.5 * (this.x[k] + xg[k]);
        for (const d of od) d.update(c);
      }
      // the limit is lifted one iteration at a time while the update still goes the same way (two saturated transistors
      // cut off at once come down their junctions' exponential about one thermal voltage per iteration)
      if (!op && !conv && iter + 1 >= limit && limit < hard && !rev) limit++;
      if (conv && rd.length) {
        let ok = true;
        for (const d of rd) if (!d.converged(c)) { ok = false; break; }
        if (!ok && !op && iter >= 2) {
          // the parts' current tests share the round-off floor of the KCL rows
          const fl = this.kclFloor();
          if (fl > o.abstol) {
            CONV.abstol = fl;
            ok = true;
            for (const d of rd) if (!d.converged(c)) { ok = false; break; }
            CONV.abstol = o.abstol;
          }
        }
        conv = ok;
      }
      if (conv) break;
    }
    this.iters = iter + 1;
    if (!conv) { back(); return { dev: worst, singular: -1 }; }
    for (let k = 0; k < S; k++) if (!isFinite(this.x[k])) { back(); return { dev: worst, singular: -1 }; }
    // engine.rs load_states_at_solution: after a converged transient solve the parts that own integration states load once
    // more at the solution (their last load was at the iterate before it), so the charges, the limiting memory and the
    // values their accept reads are the solution's; the matrix of that load is thrown away
    if (!op && this.hasIter && this.solDevs.length) {
      if (this.solA.length !== S * S) { this.solA = new Float64Array(S * S); this.solZ = new Float64Array(S); }
      this.solA.fill(0); this.solZ.fill(0);
      const sc: Ctx = { ...c, A: this.solA, z: this.solZ };
      for (const d of this.solDevs) if (d.nl) { if (d.rust) d.limitLoad(sc, false); d.stampNL(sc); }
    }
    // engine.rs step: a part whose discrete state this solution changes cuts the step (to EVENT_TOL), so the change
    // happens at the crossing, not up to a whole step after it
    const ev = locate && this.evDevs.some(d => d.event(c));
    if (ev && dt > EVENT_TOL) { back(); return { dev: null, singular: -1, event: true }; }
    // engine.rs step: the truncation check of the solved step (the states before accept), which may turn it down. Every
    // part's integration states are taken at the solution (engine.rs load_states_at_solution loads them there)
    if (judge && judge(c, ev)) { back(); return { dev: null, singular: -1, lte: true }; }
    this.t = t;
    for (let k = 0; k < this.devs.length; k++) {
      const d = this.devs[k];
      if (op && (OP_HOLD.has(d.part.type) || DISCRETE.has(d.part.type))) continue;
      d.smooth = false;
      if (op && OP_NO_EDGE.has(d.part.type)) {
        // the clock level is taken, no edge acted on: the stored bit and the outputs stay
        const s = d.save(); d.accept(c); d.restore({ ...s, lastClk: (d.save() as { lastClk: boolean }).lastClk });
      } else d.accept(c);
      if (!op && this.heatDev[k]) this.heat(d, c);
      if (d.matrixChanged) { d.matrixChanged = false; if (!d.perStep) this.linDirty = true; this.factorValid = false; }
    }
    for (let i = 1; i < this.N; i++) this.v[i] = this.x[i - 1];
    return null;
  }

  /** Junction self-heating of the parts this engine gives a temperature (reg, vref, op-amp): Tj = Ta + P Rth, with the time
   *  constant Rth Cth, moved once per accepted step (one step behind the power, where the Rust engine iterates it inside the
   *  step). The semiconductors have no temperature model here, so they do not heat (docs/DEVICES.md, Junction self-heating). */
  private heat(d: Dev, c: Ctx) {
    const sp = d.part.p ?? {};
    if (d.part.type !== 'reg' && d.part.type !== 'vref' && d.part.type !== 'opamp') return;
    const ja = Number(sp.rth_ja), rth = ja > 0 ? ja : (Number(sp.rth_jc) > 0 ? Number(sp.rth_jc) : 0) + (Number(sp.rth_ca) > 0 ? Number(sp.rth_ca) : 0);
    if (!(rth > 0) || !isFinite(rth)) return;
    const ta = sp.tamb !== undefined && sp.tamb !== '' ? Number(sp.tamb) : sp.temp !== undefined && sp.temp !== '' ? Number(sp.temp) : 25; // these three default to temp 25 C (devices.ts)
    const cth = Number(sp.cth) > 0 ? Number(sp.cth) : 0;
    let pw = 0;
    d.n.forEach((n, k) => { pw += nv(c, n) * (d.pinI[k] ?? 0); });
    const tinf = Math.min(400, ta + Math.max(0, pw) * rth);
    const h = d as Dev & { tj?: number };
    const prev = h.tj ?? ta;
    const tj = cth > 0 ? tinf + (prev - tinf) * Math.exp(-this._dt / (rth * cth)) : tinf;
    h.tj = tj;
    if (Math.abs(tj - (d.p.temp ?? 25)) > 1e-9) { d.p.temp = tj; d.matrixChanged = true; }
  }

  advance(simSec: number, maxMs: number): AdvanceReport {
    const t0 = performance.now();
    const rep: AdvanceReport = { steps: 0, simTime: 0, wallMs: 0, diags: [] };
    if (!this.ok) { rep.halted = true; return rep; }
    const flushNotes = () => { if (this.notes.length) { rep.diags.push(...this.notes); this.notes.length = 0; } };
    // a program halted by its debugger holds the circuit where it is until debug resumes it (live.rs advance)
    if (this.dbgDevs.length && this.debugHalted()) { flushNotes(); rep.wallMs = performance.now() - t0; return rep; }
    const dt = this._dt;
    // whole live steps (the caller carries the remainder); the last step may end past them, as live.rs advance steps while
    // t is short of the target (after an event the steps are shorter and do not land on the live step grid). A request
    // shorter than one live step - the remainder of the last interval of a run - is stepped to the requested time, as
    // live.rs advance does: flooring it to no whole step answered "no step" for ever there (a run stopped 3.4e-9 s short
    // of 4 ms and every later advance returned nothing).
    const n = Math.floor(simSec / dt + 1e-9);
    const tStart = this.t, target = tStart + (n > 0 ? n * dt : Math.max(0, simSec));
    let k = 0;
    while (target - this.t > 1e-9 * dt) {
      let r = this.step();
      if (r === 'restart') continue;
      // the convergence doctor: a step that did not converge is tried again with other settings, kept once one works
      if (r) {
        const first = this.failDiag(r.f, r.h), note = this.rescue(first);
        if (note) { rep.diags.push(note); r = null; }
      }
      if (r) {
        rep.diags.push(this.failDiag(r.f, r.h));
        this.ok = false;
        rep.halted = true;
        break;
      }
      rep.steps++;
      if (this.onStep) this.onStep();
      let fatal = false;
      for (const d of this.devs) if (d.fatal) {
        rep.diags.push(diag(d.fatal.code, d.fatal.message, d.fatal.fix, [d.id], [], 'error', this.t));
        d.fatal = null; fatal = true;
      }
      // the Console lines a part wrote before its error are kept (WASM takes them with the error: a ctrl script's print
      // before a division by zero)
      if (fatal) { this.takePartLogs(); this.ok = false; rep.halted = true; break; }
      for (const d of this.devs) if (d.events.length) {
        for (const e of d.events) rep.diags.push(diag('W_EVENT', e, `Replace ${d.id} or reduce the current.`, [d.id], d.part.pins.slice(0, 1), 'warning', this.t));
        d.events.length = 0;
      }
      for (const d of this.talkDevs) for (const e of (d as Talker).takeDiags!()) {
        rep.diags.push(diag(e.code, e.message, e.fix, [d.id], [], e.severity || 'warning', e.time ?? this.t));
        if (e.halt) { this.ok = false; rep.halted = true; fatal = true; }
      }
      // Console lines are collected after every accepted step, part by part, at the engine's time (engine.rs
      // collect_dev_diags), so lines of two parts keep the order of their steps
      this.takePartLogs();
      this.dig?.record(this.t);
      if (fatal) break;
      if (this.dbgDevs.length && this.debugHalted()) break;
      if ((++k & 15) === 15 && performance.now() - t0 > maxMs) break;
    }
    flushNotes();
    rep.simTime = this.t - tStart;
    rep.wallMs = performance.now() - t0;
    return rep;
  }

  /** One accepted step, as engine.rs step (ngspice DCtran): land exactly on the next breakpoint (or split the gap before
   *  it in two), cut a step that sees a discrete state change to EVENT_TOL, divide one that does not converge by 8 (order
   *  1) down to delmin, and check every step but the first after a restart for its truncation error (lte_step): a step
   *  whose estimate allows at most 0.9 of it is solved again at that estimate. The next step is the estimate, at most
   *  twice this one; the order goes to 2 (trapezoidal) when the order-2 estimate allows more than 1.05 of the step.
   *  After a breakpoint order 1 and at most a tenth of min(step before it, gap to the next); after a state change the
   *  integration restarts (order 1, no truncation check on its first point) from max(h, EVENT_TOL), at most a tenth of
   *  the way to the next breakpoint. */
  private step(): { f: { dev: Dev | null; singular: number }; h: number } | 'restart' | null {
    const ms = this.maxStepNow();
    let h = Math.min(this.hNext > 0 ? this.hNext : ms, ms);
    const bp = this.nextBp();
    let hitBp = false;
    if (isFinite(bp) && this.t + h >= bp - 1e-15 * (1 + Math.abs(bp))) { this.saveDelta = h; h = bp - this.t; hitBp = true; }
    else if (isFinite(bp) && this.t + 2 * h > bp) h = 0.5 * (bp - this.t);
    let atMin = false, lteBack: number | null = null, forced = false, jumped = false;
    const hFirst = ms, t0 = this.t;
    let last: { dev: Dev | null; singular: number } | null = null;
    // the truncation estimates of the step being solved (engine.rs hl and the order-2 h2)
    let hl = Infinity, h2 = Infinity, trap = false, gear: [number, number, number] | undefined;
    const judge = (c: Ctx, ev: boolean): boolean => {
      this.collect(c);
      hl = forced ? Infinity : this.lteStep(h, trap || !!gear);
      h2 = Infinity;
      if (hl <= 0.9 * h && !ev && !atMin) return true;
      if (this.order1 && this.trap && !forced) h2 = this.lteStep(h, true);
      return false;
    };
    const fail = (f: { dev: Dev | null; singular: number }) => {
      // too near singular for 1 pS on the very first step: start again with 1 nS (fresh devices: the failed tries left theirs)
      if (f.singular >= 0 && !this.gminAll && t0 === 0) { this.load(this.doc); this.gmin = GMIN_SAFE; this.gminAll = true; this.linDirty = true; return 'restart' as const; }
      return { f, h };
    };
    for (;;) {
      if (h < this.delmin) {
        if (atMin) return fail(last ?? { dev: null, singular: -1 });
        atMin = true; h = this.delmin; hitBp = false;
      }
      // Gear-2 needs two accepted charges behind it (the first steps after a restart are backward Euler); a window of the
      // ringing guard runs it, the trapezoidal rule otherwise
      const order2 = !this.order1 && this.trap, useGear = this.gear2 || this.gearLeft > 0;
      trap = order2 && !useGear;
      gear = undefined;
      if (order2 && useGear && this.npts >= 2 && this.times[0] > this.times[1]) {
        const h1 = this.times[0] - this.times[1], rho = h / h1;
        gear = [(1 + 2 * rho) / ((1 + rho) * h), -(1 + rho) / h, rho * rho / ((1 + rho) * h)];
      }
      const jumpNow = jumped && h === hFirst;
      const r = this.stepOnce(h, false, !trap, true, judge, jumpNow ? JUMP_ITER : 0, gear);
      if (!r) break;
      if (r.event) { this.rejected++; h = Math.max(h * 0.3, EVENT_TOL * 0.5); hitBp = false; continue; }
      if (r.lte) { this.rejected++; lteBack = h; h = hl; hitBp = false; continue; }
      last = r;
      if (r.singular >= 0) {
        // a step the truncation check turned down but Newton had solved, cut until the matrix is singular at round-off:
        // the step the check turned down is taken as it stands
        if (lteBack !== null) { h = lteBack; lteBack = null; forced = true; hitBp = false; continue; }
        if (!jumped && h < 1e-6 * hFirst) { jumped = true; h = hFirst; forced = true; hitBp = false; this.order1 = true; continue; }
        return fail(r);
      }
      if (lteBack !== null && h < LTE_NEWTON_GAP * lteBack) { h = lteBack; forced = true; lteBack = null; hitBp = false; continue; }
      this.rejected++;
      // a state that must jump (a regenerative pair flipping) has no solution near the old one at any small step: one
      // backward-Euler step of the largest size (up to 200 Newton iterations) jumps to it, as a long step does in ngspice
      if (!jumped && h / 8 < this.delmin && h < 1e-6 * hFirst) { jumped = true; h = hFirst; forced = true; hitBp = false; this.order1 = true; continue; }
      h /= 8; hitBp = false; this.order1 = true;
    }
    // order for the next step (ngspice: try order 2, keep 1 unless it allows > 1.05 h)
    let hn = forced ? h : Math.min(hl, 2 * h);
    let nextOrder1 = this.order1;
    if (this.order1 && this.trap && !forced && isFinite(h2) && h2 > 1.05 * h) { nextOrder1 = false; hn = Math.min(h2, 2 * h); }
    if (this.npts === 0) {
      // first point after the DC point / a restart: no truncation check, keep delta (dctran.c "firsttime")
      hn = h; nextOrder1 = true;
    }
    if (this.trap && !this.gear2) {
      if (this.gearLeft > 0 && !trap) {
        // a step of the guard's window (Gear-2, or backward Euler after a restart: both damp)
        this.gearLeft--;
        if (gear) this.ring.gearSteps++;
        this.watchRinging(false, this.t);
      } else this.watchRinging(trap, this.t);
    }
    if (hitBp) this.t = bp;
    this.rotateStates();
    this.times = [this.t, this.times[0], this.times[1], this.times[2]];
    this.npts++;
    this.steps++;
    let hard = false;
    for (const d of this.devs) if (d.changed) { d.changed = false; if (!d.smooth) hard = true; }
    this.order1 = nextOrder1;
    if (hitBp) {
      // first point after a breakpoint: order 1, delta limited (dctran.c 580)
      this.order1 = true;
      const nb = this.nextBp(), gap = isFinite(nb) ? nb - this.t : Infinity;
      hn = Math.min(hn, 0.1 * Math.min(this.saveDelta, gap));
    }
    if (hard) {
      // a part changed a discrete state: restart integration without history across it, from max(h, EVENT_TOL), at most a
      // tenth of the way to the next breakpoint, at least EVENT_TOL (or the gap). A change a part reports as smooth (an
      // Edge ramp: continuous in value and slope) keeps the order and step history, as engine.rs AcceptCtx::smooth does.
      this.order1 = true;
      this.npts = 0;
      hn = Math.min(hn, Math.max(h, EVENT_TOL));
      const nb = this.nextBp();
      hn = Math.max(Math.min(hn, 0.1 * (nb - this.t)), Math.min(EVENT_TOL, nb - this.t));
    }
    hn = Math.min(hn, ms);
    this.hNext = Math.max(hn, this.delmin);
    return null;
  }

  /** live.rs rescue_step: the failed step again with more Newton iterations, then a gmin of 1 nS and 100 nS on the nets
   *  without a DC path (the gmin of this engine), Gear integration, a tenth of the max step, each adding to the ones before
   *  and kept once a step goes through. Returns the note (W_CONVERGENCE_AIDS) or null after restoring the settings. */
  private rescue(first: Diag): Diag | null {
    const saved = { itl: this.itl, gmin: this.gmin, gear2: this.gear2, cap: this.msCap };
    const rungs: [string, () => void][] = [['a slower, finer DC solve and more Newton iterations', () => { this.itl = Math.max(this.itl, 100); }]];
    for (const g of [1e-9, 1e-7]) if (this.gmin < g) rungs.push([`a gmin of ${g === 1e-9 ? '1 nS' : '100 nS'} (the conductance that holds a net with no DC path to ground)`, () => { this.gmin = Math.max(this.gmin, g); this.linDirty = true; this.factorValid = false; }]);
    if (this.trap && !this.gear2) rungs.push(['Gear integration (second order, damps ringing)', () => { this.gear2 = true; }]);
    const ms = Math.min(this._dt, this.msCap);
    if (isFinite(ms)) rungs.push([`a maximum step of ${fmtS(ms / 10)}`, () => { this.msCap = ms / 10; this.hNext = Math.min(this.hNext, ms / 10); }]);
    for (const [words, apply] of rungs) {
      apply();
      const r = this.step();
      if (r === null) {
        const why = first.message.replace(/\.$/, '');
        const auto = this.gmin === saved.gmin && this.gear2 === saved.gear2 && this.msCap === saved.cap;
        return diag('W_CONVERGENCE_AIDS', `The first run stopped (${why}). Simulate ran it again with ${words}. The result is from that run.`,
          auto ? 'These settings are automatic and are not saved in the circuit.' : 'To run this way from the start, press Fix convergence in the WASM engine or Simulate.', first.parts, first.at, 'warning', this.t);
      }
      if (r === 'restart') return null;
    }
    this.itl = saved.itl; this.gmin = saved.gmin; this.gear2 = saved.gear2; this.msCap = saved.cap; this.linDirty = true; this.factorValid = false;
    return null;
  }

  private failDiag(f: { dev: Dev | null; singular: number }, dt: number): Diag {
    const tt = this.t;
    if (f.singular >= 0) {
      const c = f.singular;
      if (c < this.topo.nNets - 1) {
        const net = c + 1;
        const ids = new Set<string>(), at: Pt[] = [];
        this.doc.parts.forEach((p, i) => this.topo.pinNets[i].forEach((pn, j) => { if (pn === net) { ids.add(p.id); at.push(p.pins[j]); } }));
        return diag('E_SINGULAR', `The matrix is singular at ${describeNet(this.topo, net)}: its voltage is not defined.`,
          'Give this net a DC path to ground, or remove the loop of ideal sources around it.', [...ids], at, 'error', tt);
      }
      const d = this.devs.find(d => d.br >= 0 && c >= d.br && c < d.br + d.nBranch) || null;
      return diag('E_SINGULAR', `The matrix is singular at the branch of ${d ? d.id : 'a source'}: its current is not defined.`,
        `Check ${d ? d.id : 'the source'} for a loop of voltage sources or inductors.`, d ? [d.id] : [], d ? d.part.pins.slice(0, 2) : [], 'error', tt);
    }
    const d = f.dev;
    const c = this.ctx();
    const fmt = (s: number) => (s >= 1e-3 ? (s * 1e3).toPrecision(3) + ' ms' : s >= 1e-6 ? (s * 1e6).toPrecision(3) + ' µs' : (s * 1e9).toPrecision(3) + ' ns');
    return diag('E_NEWTON', `Newton did not converge at t = ${fmt(tt)} (step ${fmt(dt)}, divided down to ${fmt(this.delmin)}): ${d ? d.id + ' changed most (' + d.nlDesc(c) + ')' : 'no device settled'}.`,
      d ? `Add series resistance to ${d.id}, check its parameters, or reduce the timestep.` : 'Reduce the timestep.', d ? [d.id] : [], d ? d.part.pins.slice() : [], 'error', tt);
  }

  /** the parts whose takeDiags / takeLog the engine drains (j2/mcu.ts) */
  private talkDevs: Dev[] = [];
  private logDevs: Dev[] = [];
  private logBuf: { t: number; part: string; text: string }[] = [];
  /** the parts' new Console lines into the engine's buffer, at the engine's time */
  private takePartLogs() { for (const d of this.logDevs) for (const l of (d as Talker).takeLog!()) if (this.logBuf.length < 10000) this.logBuf.push({ t: this.t, part: d.id, text: l.text }); }
  /** Console lines the parts wrote since the last call (an MCU's print), as the WASM engine's takeLogs. */
  takeLogs(): { t: number; part: string; text: string }[] { const out = this.logBuf; this.logBuf = []; return out; }

  frame(): Frame {
    const pinI = this.devOfPart.map((d, i) => (d ? d.pinI : this.pinZero[i]));
    const extra: Record<string, Record<string, number>> = {};
    for (const d of this.extraDevs) { const e = d.extra(), tj = (d as { tj?: number }).tj; if (e || tj !== undefined) extra[d.id] = { ...(e ?? {}), ...(tj !== undefined ? { tj } : {}) }; }
    return { t: this.t, nodeV: this.v, pinI, netOfPoint: this.topo ? this.topo.netOf : new Map(), extra };
  }
}

export { pkey };
/** a part that raises diagnostics while it runs and writes Console lines (j2/mcu.ts McuRun) */
interface Talker { takeDiags?(): { code: string; message: string; fix: string; severity?: 'error' | 'warning'; time?: number; halt?: boolean }[]; takeLog?(): { t: number; text: string }[] }
