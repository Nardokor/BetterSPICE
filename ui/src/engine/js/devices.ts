// Device models for the JS live engine. Backward-Euler companion models, Newton for junctions.
// Pin currents are reported INTO the part (docs/DEVICES.md).
import type { BscPart } from '../types';
import { gndDomain, regKind } from '../types';
import { pnjlim, pnjlimL } from './solver';
import { funcShape, shapeValue, type FuncShape } from '../funcgen';
import { squareShape, batteryVoc, batR, pwlRepeat, pwlLocal, otherWaveAt } from '../sourcewave';
import { wireGeom } from '../wiregeom';
import { Script, ScriptError } from './rhai';
import { engineValue } from '../format';
import { DioModel, type DioT } from './dioModel';
import { lossWants } from '../lossModel';
import { isBsim3 } from './bsim3';
import { cgdCharge, chargeAndCap } from './cgdCurve';

// the thermal voltage at 300.15 K, the Rust engine's num::VT (k / q x 300.15): 0.025852 (300 K) put every junction about 0.05 % off
export const VT = 1.38064852e-23 / 1.6021766208e-19 * 300.15;

export interface Ctx {
  S: number;
  A: Float64Array;
  z: Float64Array;
  x: Float64Array;
  t: number;
  dt: number;
  /** trapezoidal integration for C and L (else backward Euler) */
  trap?: boolean;
  /** Gear-2 (variable-step BDF2, engine.rs gear_c) weights [a0, a1, a2] of the step: dq/dt = a0 q + a1 q[-1] + a2 q[-2];
   *  undefined unless the step uses Gear-2 (the ringing guard's window), trap is then false */
  gear?: [number, number, number];
  /** a step of the DC operating point (Rust Mode::Dc / AcceptCtx dc) */
  dc?: boolean;
  /** the start point of a circuit that starts at rest (an ic on a capacitor or inductor, or `start: rest`): every node
   *  at 0 V and no operating point solved (engine.rs uic_start / AcceptCtx uic). Only the parts' accept at that point
   *  sees it; a state that would settle to the currents there starts at rest instead. */
  uic?: boolean;
  /** the live max step (Rust LoadCtx max_step) */
  ms?: number;
  /** the solution and time at the start of this step (Rust AcceptCtx x_prev, t_prev) */
  xp?: Float64Array;
  tp?: number;
  /** the share of the independent sources of the DC solve's source stepping (Rust LoadCtx srcfact): 1 but there */
  sf?: number;
}

/** The integration states of a solved step (engine.rs States: q[0] and c[0]): every charge or flux of the parts with its
 *  value and its derivative (dq/dt, the current of a charge, the voltage of a flux) at the solution of the step, in the
 *  same order on every step. The engine keeps their history and estimates the truncation error from them (lte_step). */
export interface LteRec { q: number[]; c: number[]; flux: boolean[]; /** the states recorded so far (the arrays may be longer: the engine trims them) */ n?: number }
/** Record one state: charge or flux q and its derivative cq (0 at the DC point, as LoadCtx::integrate in Mode::Dc); `flux`
 *  for a flux (engine.rs StKind::Flux, whose derivative is a voltage), else a charge. */
export function recState(c: Ctx, o: LteRec, q: number, cq: number, flux = false) {
  // written in place (the engine records about every step; emptying the arrays first made them grow again each time)
  const k = o.n ?? o.q.length;
  o.q[k] = q; o.c[k] = c.dc ? 0 : cq; o.flux[k] = flux;
  if (o.n !== undefined) o.n = k + 1;
}
/** The integration rule of a step for a charge q with derivative cq: dq/dt = ag0 q + hist(q1, q2, c1), where q1, q2 are
 *  the charges of the last two accepted points and c1 the derivative at the last one (engine.rs LoadCtx::integrate):
 *  trapezoidal 2 / h, backward Euler 1 / h, Gear-2 its weights. */
export function ag0(c: Ctx) { return c.gear ? c.gear[0] : c.trap ? 2 / c.dt : 1 / c.dt; }
/** osc.rs tuned_ag0 as a step: the dt with 2 / dt = w / tan(w dt / 2) under the trapezoidal rule, so an L and a C at w
 *  ring at exactly w at any step (plain trapezoidal is (w dt)^2 / 12 slow); the plain dt off the trapezoidal rule or for
 *  w dt / 2 of 1 or more. */
export function tunedDt(c: Ctx, w: number) { if (c.dc || !c.trap || c.gear) return c.dt; const x = w * c.dt / 2; return x > 0 && x < 1 ? 2 * Math.tan(x) / w : c.dt; }
export function qhist(c: Ctx, q1: number, q2: number, c1: number) { return c.gear ? c.gear[1] * q1 + c.gear[2] * q2 : -ag0(c) * q1 - (c.trap ? c1 : 0); }

export const nv = (c: Ctx, n: number) => (n > 0 ? c.x[n - 1] : 0);
/** The stamp guard of the sparse LU (solver.ts Lu): while it is on, the mask marks the positions outside the pattern of
 *  A, and a stamp that leaves a nonzero at one of them is noted, so the engine knows whether the matrix it factors is
 *  zero there without reading every such position. Every write into a matrix in this file goes through gw() (each one is
 *  `A[i] += v` or `A[i] -= v`, then gw(A, i)); Lu.verify checks it in the tests. */
let GMASK: Uint8Array | null = null, GHIT = false;
export function guardOn(mask: Uint8Array | null) { GMASK = mask; GHIT = false; }
/** The guard off; whether a stamp left a nonzero outside the pattern since guardOn. */
export function guardOff(): boolean { GMASK = null; return GHIT; }
const gw = (A: Float64Array, i: number) => { if (GMASK !== null && GMASK[i] === 1 && A[i] !== 0) GHIT = true; };
/** Conductance g between nodes a and b. */
export function stG(c: Ctx, a: number, b: number, g: number) {
  const S = c.S, A = c.A;
  if (a > 0) { const i = (a - 1) * S + a - 1; A[i] += g; gw(A, i); }
  if (b > 0) { const i = (b - 1) * S + b - 1; A[i] += g; gw(A, i); }
  if (a > 0 && b > 0) { const i = (a - 1) * S + b - 1, j = (b - 1) * S + a - 1; A[i] -= g; gw(A, i); A[j] -= g; gw(A, j); }
}
/** Current i flowing from a to b inside the element (leaves node a, enters node b). */
export function stI(c: Ctx, a: number, b: number, i: number) {
  if (a > 0) c.z[a - 1] -= i;
  if (b > 0) c.z[b - 1] += i;
}
/** Transconductance: current gm*(V(cp)-V(cn)) flowing from a to b inside the element. */
export function stGm(c: Ctx, a: number, b: number, cp: number, cn: number, gm: number) {
  const S = c.S, A = c.A;
  const add = (r: number, col: number, v: number) => { if (r > 0 && col > 0) { const i = (r - 1) * S + col - 1; A[i] += v; gw(A, i); } };
  add(a, cp, gm); add(a, cn, -gm); add(b, cp, -gm); add(b, cn, gm);
}
/** Matrix entry by raw row/col index (0-based system rows). */
export const at = (c: Ctx, r: number, col: number, v: number) => { if (r >= 0 && col >= 0) { const A = c.A, i = r * c.S + col; A[i] += v; gw(A, i); } };
export const row = (n: number) => n - 1; // node -> system row (-1 for ground)

/** Highest source frequency (Hz): the WASM engine refuses more (crates/bs-engine/src/params.rs MAX_FREQ), the JS fallback must too. */
export const MAX_FREQ = 1e15;

export type ParamSpec = Record<string, { def: any; min?: number; max?: number; gt?: number; str?: boolean; unit?: string }>;

export abstract class Dev {
  /** stamps the matrix on every Newton iteration */
  nl = false;
  /** needs Newton iterations (rhs depends on the solution) */
  iter = false;
  /** matrix depends on state that changes between steps */
  perStep = false;
  nBranch = 0;
  br = -1;
  nInternal = 0;
  internal: number[] = [];
  pinI: number[];
  p: Record<string, any> = {};
  /** set by models that change their matrix in accept() */
  matrixChanged = false;
  /** a part this engine leaves open (no model for its variant, E_MODEL): it joins no nets for gmin (JsEngine weak nets) */
  open = false;
  events: string[] = [];
  /** extra diagnostics found while loading (e.g. E_SCRIPT compile errors) */
  loadDiags: { code: string; message: string; fix: string; severity?: 'error' | 'warning' }[] = [];
  /** set when the device cannot continue (runtime script error); the engine halts with this diag */
  fatal: { code: string; message: string; fix: string } | null = null;
  abstract spec: ParamSpec;

  constructor(public part: BscPart, public n: number[]) {
    this.pinI = n.map(() => 0);
  }
  get id() { return this.part.id; }

  init(): string[] {
    const errs: string[] = [];
    const src = this.part.p || {};
    for (const [k, s] of Object.entries(this.spec)) {
      let v = src[k] !== undefined ? src[k] : s.def;
      if (!s.str && typeof v === 'boolean') v = v ? 1 : 0;
      // an emptied text field is no value (Part::has): the default, as the engine
      if (!s.str && typeof v === 'string' && !v.trim()) v = s.def;
      if (!s.str && v !== undefined && v !== null && typeof v !== 'number' && !Array.isArray(v)) {
        // text reads as the engine reads it (params.rs part_value: "10k", "4k7" on a resistor), not as JS Number ("10k" was
        // "not a number" here and ran the default)
        const f = typeof v === 'string' ? engineValue(v, this.part.type, k) : Number(v);
        if (isNaN(f)) { errs.push(`${this.id}: ${k} = ${JSON.stringify(v)} is not a number.`); v = s.def; } else v = f;
      }
      if (typeof v === 'number') {
        const bad = !isFinite(v) && v !== Infinity ? true
          : (s.gt !== undefined && !(v > s.gt)) || (s.min !== undefined && v < s.min) || (s.max !== undefined && v > s.max);
        if (bad || isNaN(v)) {
          if (typeof v === 'number' && isFinite(v) && s.max !== undefined && v > s.max && k === 'freq') {
            // the WASM engine's wording (params.rs): "<id> parameter freq = 1e16 is out of range. Allowed values: 0 to 1e15."
            const fmt = (x: number) => (x === 0 || (Math.abs(x) >= 1e-3 && Math.abs(x) < 1e6) ? String(x) : x.toExponential().replace('e+', 'e'));
            errs.push(`${this.id} parameter ${k} = ${fmt(v)} is out of range. Allowed values: ${fmt(s.gt ?? s.min ?? 0)} to ${fmt(s.max)}.`);
            v = s.def;
            this.p[k] = v;
            continue;
          }
          const range = s.gt !== undefined ? `${k} > ${s.gt}` : [s.min !== undefined ? `${k} ≥ ${s.min}` : '', s.max !== undefined ? `${k} ≤ ${s.max}` : ''].filter(Boolean).join(' and ');
          errs.push(`${this.id}: ${k} = ${v} is invalid. Allowed range: ${range}.`);
          v = s.def;
        }
      }
      this.p[k] = v;
    }
    // the values were set by key: past a dozen V8 keeps such an object as a hash table, whose every read in the parts'
    // equations (an op-amp block's 5 evaluations a Newton iteration) costs a lookup; a copy has fixed fields, the same values
    this.p = { ...this.p };
    this.setup();
    return errs;
  }
  setup() {}
  stampA(_c: Ctx) {}
  stampZ(_c: Ctx) {}
  stampNL(_c: Ctx) {}
  /** After a Newton solve: update iteration variables, return the size of the change (0 = converged). */
  update(_c: Ctx): number { return 0; }
  /** The part follows engine.rs newton with the Rust device interface: limitLoad before its stamps, converged after the
   *  solve, instead of update(). */
  rust = false;
  /** Whether the part has a discrete state (an own event()): its accept() decides at the solution, so it keeps c.x. */
  get discrete(): boolean { return this.event !== Dev.prototype.event; }
  /** Whether the part gives frame extras (an own extra()). */
  get hasExtra(): boolean { return this.extra !== Dev.prototype.extra; }
  /** The limiting of the Rust part's load (Device::load): the solution in c.x limited against the point of the last load,
   *  kept as the point the next stamps linearise at. `pred`: the first iteration of a transient point takes the solution
   *  as it is (ngspice MODEINITPRED). Returns noncon, whether a junction was limited. */
  limitLoad(_c: Ctx, _pred: boolean): boolean { return false; }
  /** Device::converged at the solution in c.x (ngspice DEVconvTest: the currents predicted there from the last stamps'
   *  linearisation against the currents stamped), with the tolerances in CONV. */
  converged(_c: Ctx): boolean { return true; }
  /** The largest change of the part's pin voltages between two iterates (the worst part of an E_NEWTON message). */
  moved(c: Ctx, xo: Float64Array): number { let m = 0; for (const n of this.n) if (n > 0) m = Math.max(m, Math.abs(c.x[n - 1] - xo[n - 1])); return m; }
  accept(_c: Ctx) {}
  /** The part's integration states at the solution in c.x, before accept() (Rust: the charges and fluxes its load gave
   *  LoadCtx::integrate): what accept() would store, without storing it. With c.dc (the history frozen after the DC point,
   *  a start at rest or an edit) the charges the part holds, as uic_start records C ic. Parts without a charge or flux
   *  record nothing. */
  lte(_c: Ctx, _o: LteRec) {}
  /** Whether accept() would change a discrete state for the solution in c.x (Rust Device::event): the engine then cuts
   *  the step until it ends within EVENT_TOL of the crossing, so the state changes there and not at the end of the step. */
  event(_c: Ctx): boolean { return false; }
  /** Set by accept() when a discrete state changed (Rust accept returning true): the engine restarts the integration. */
  changed = false;
  /** Set by accept() with changed when the change leaves the analog solution and its slope continuous (engine.rs
   *  AcceptCtx::smooth: a digital output transition is an Edge ramp, and a pushed or cancelled delay-queue entry only
   *  changes when the output will move next): the engine keeps its integration order and step history across it. */
  smooth = false;
  /** accept() at the DC operating point (Rust AcceptCtx dc: true): no clock edges, no heating. */
  dcAccept(c: Ctx) { this.accept(c); }
  /** The next corner of this part's waveform after t (Rust Device::next_breakpoint): a step ends exactly there. */
  nextBreakpoint(_t: number): number { return Infinity; }
  /** The largest step this part allows (Rust Device::max_step). */
  maxStep(): number { return Infinity; }
  /** Names the model whose state save() gives, for a type with more than one: an edit hands the state on only to the same model. */
  stateTag = '';
  save(): any { return null; }
  restore(_s: any) {}
  /** The state a step the engine turns down (Newton failure, event, truncation error) goes back to: save() by default.
   *  A part whose restore() rebuilds its output edges at their end (a load or an edit) keeps them as they were here
   *  instead: a turned-down step must leave a transition in progress as it was (engine.rs keeps device state across a
   *  rejected step). */
  snap(): any { return this.save(); }
  unsnap(s: any) { this.restore(s); }
  /** Description of the iteration state for E_NEWTON messages. */
  nlDesc(c: Ctx): string { return this.n.map((n, i) => `pin ${i + 1} ${nv(c, n).toFixed(3)} V`).join(', '); }
  extra(): Record<string, number> | null { return null; }
}

/* ------------------------------------------------------------ passives */
class Res extends Dev {
  spec: ParamSpec = { r: { def: 1000, gt: 0 } };
  stampA(c: Ctx) { stG(c, this.n[0], this.n[1], 1 / this.p.r); }
  accept(c: Ctx) { const i = (nv(c, this.n[0]) - nv(c, this.n[1])) / this.p.r; this.pinI[0] = i; this.pinI[1] = -i; }
}
/** First symbol of an isolated ground domain: r_iso in parallel with c_iso (backward Euler) to the main ground.
 *  JsEngine creates it for one symbol per domain. */
export class IsoGnd extends Dev {
  spec: ParamSpec = { r_iso: { def: 1e9, gt: 0 }, c_iso: { def: 1e-11, min: 0 } };
  // passive.rs IsoGnd: c_iso is a Cap2, integrated by the engine's rule like every capacitor (trapezoidal; it was backward
  // Euler here), and one of the engine's integration states
  cs = new JCapState();
  stampA(c: Ctx) { stG(c, this.n[0], 0, 1 / this.p.r_iso + this.cs.k(c) * this.p.c_iso); }
  stampZ(c: Ctx) { if (this.p.c_iso > 0) stI(c, this.n[0], 0, this.cs.hist(c, this.p.c_iso * this.cs.v)); }
  accept(c: Ctx) {
    const v = nv(c, this.n[0]), ci = this.p.c_iso;
    this.cs.accept(c, ci * v, ci * this.cs.v, v);
    this.pinI[0] = v / this.p.r_iso + (ci > 0 ? this.cs.i : 0);
  }
  lte(c: Ctx, o: LteRec) { if (this.p.c_iso > 0) { const v = nv(c, this.n[0]); this.cs.rec(c, o, this.p.c_iso * v, this.p.c_iso * this.cs.v); } }
  save() { return [this.cs.v, this.cs.i]; }
  restore(s: any) { if (Array.isArray(s)) { this.cs.v = s[0]; this.cs.i = s[1] ?? 0; } }
}
class Pot extends Dev {
  spec: ParamSpec = { r: { def: 10000, gt: 0 }, pos: { def: 0.5, min: 0, max: 1 }, r_end: { def: undefined } };
  r1 = 0; r2 = 0;
  // Rust passive.rs pot_split: the taper of the variant (log, rlog, else linear) and the end resistance r_end (0.5 % of r
  // by default) on both sides; the JS split had no end resistance, so a 10 k pot at 0.7 was 7000 / 3000 ohm, not 7050 / 3050
  setup() {
    const pos = Math.min(1, Math.max(0, this.p.pos)), r = this.p.r;
    const log = (x: number) => (Math.pow(10, 2 * x) - 1) / 99;
    const v = this.part.variant, f = v === 'log' ? log(pos) : v === 'rlog' ? 1 - log(1 - pos) : pos;
    const re = Number(this.p.r_end), rEnd = Number.isFinite(re) && this.p.r_end !== undefined && this.p.r_end !== null && this.p.r_end !== '' ? Math.max(0, re) : 0.005 * r;
    this.r1 = Math.max(r * f + rEnd, 1e-3); this.r2 = Math.max(r * (1 - f) + rEnd, 1e-3);
  }
  stampA(c: Ctx) { stG(c, this.n[0], this.n[2], 1 / this.r1); stG(c, this.n[2], this.n[1], 1 / this.r2); }
  accept(c: Ctx) {
    const va = nv(c, this.n[0]), vb = nv(c, this.n[1]), vw = nv(c, this.n[2]);
    const i1 = (va - vw) / this.r1, i2 = (vw - vb) / this.r2;
    this.pinI[0] = i1; this.pinI[1] = -i2; this.pinI[2] = i2 - i1;
  }
}
class Cap extends Dev {
  spec: ParamSpec = { c: { def: 1e-6, gt: 0 }, ic: { def: undefined }, esr: { def: 0, min: 0 } };
  /** vprev: the voltage of the capacitance itself (behind the ESR), iprev: its current, v2: its voltage one accepted point
   *  before vprev (Gear-2) */
  vprev = 0; iprev = 0; v2 = 0;
  /** `ic` seeds the voltage once: a later value edit (setParam re-runs setup) keeps the voltage the part holds. */
  seeded = false;
  setup() {
    this.p.c = capValue(this.part, this.p.c); if (!this.seeded && typeof this.p.ic === 'number') this.vprev = this.p.ic; this.seeded = true;
    // passive.rs Cap: the ESR is a resistor to an internal node (esr), the capacitance behind it (Newton tests that node as
    // engine.rs does; the ESR was folded into one Norton branch before)
    this.nInternal = this.p.esr > 0 ? 1 : 0;
  }
  /** the node the capacitance's upper plate sits on (after the ESR) */
  top() { return this.p.esr > 0 ? this.internal[0] : this.n[0]; }
  // trapezoidal (as the Rust engine integrates every capacitor); backward Euler only when the circuit asks for it (an ESR
  // used to switch this part to backward Euler, which damps ringing: an LC tank with a 0.1 ohm loss decayed in a few cycles
  // instead of hundreds); the capacitance's voltage vc = hist + k i: i = C (ag0 vc + (a1 vprev + a2 v2)) for Gear-2
  k(c: Ctx) { return c.gear ? 1 / (this.p.c * c.gear[0]) : c.trap ? c.dt / (2 * this.p.c) : c.dt / this.p.c; }
  geq(c: Ctx) { return 1 / this.k(c); }
  hist(c: Ctx) { return c.gear ? -(c.gear[1] * this.vprev + c.gear[2] * this.v2) / c.gear[0] : this.vprev + (c.trap ? this.k(c) * this.iprev : 0); }
  stampA(c: Ctx) {
    if (this.p.esr > 0) stG(c, this.n[0], this.top(), 1 / this.p.esr);
    stG(c, this.top(), this.n[1], this.geq(c));
  }
  stampZ(c: Ctx) { stI(c, this.top(), this.n[1], -this.geq(c) * this.hist(c)); }
  accept(c: Ctx) {
    const v = nv(c, this.top()) - nv(c, this.n[1]), k = this.k(c), h = this.hist(c);
    const i = this.geq(c) * (v - h);
    this.v2 = this.vprev;
    this.vprev = h + k * i;
    this.iprev = i;
    this.pinI[0] = this.iprev; this.pinI[1] = -this.iprev;
  }
  /** passive.rs Cap2 / Cap: the charge C v of the capacitance itself (behind the ESR) and its current */
  lte(c: Ctx, o: LteRec) {
    const v = nv(c, this.top()) - nv(c, this.n[1]);
    if (c.dc) { recState(c, o, this.p.c * this.vprev, 0); return; }
    const h = this.hist(c), i = this.geq(c) * (v - h);
    recState(c, o, this.p.c * (h + this.k(c) * i), i);
  }
  save() { return [this.vprev, this.iprev]; }
  restore(s: any) { if (Array.isArray(s)) { this.vprev = s[0]; this.iprev = s[1]; } else if (typeof s === 'number') this.vprev = s; }
}
class Ind extends Dev {
  spec: ParamSpec = { l: { def: 1e-3, gt: 0 }, ic: { def: undefined }, dcr: { def: 0, min: 0 } };
  /** iprev: the current, vprev: the voltage across the inductance itself (without the DCR drop, the flux's derivative),
   *  i2: the current one accepted point before iprev (Gear-2) */
  iprev = 0; vprev = 0; i2 = 0;
  /** `ic` seeds the current once: a later value edit (setParam re-runs setup) keeps the current the part carries. */
  seeded = false;
  /** passive.rs Ind: a branch current unknown (MNA), so Newton tests the current as engine.rs does (reltol of it plus
   *  abstol); the Norton companion before had no unknown for it */
  nBranch = 1;
  setup() { if (!this.seeded && typeof this.p.ic === 'number') this.iprev = this.p.ic; this.seeded = true; }
  // passive.rs Ind load: va - vb - (dcr + ag0 L) i = the flux history (trapezoidal, Gear-2 or backward Euler by the step)
  stampA(c: Ctx) {
    const [a, b] = this.n.map(row), br = this.br;
    at(c, a, br, 1); at(c, b, br, -1); at(c, br, a, 1); at(c, br, b, -1); at(c, br, br, -(this.p.dcr + ag0(c) * this.p.l));
  }
  stampZ(c: Ctx) { c.z[this.br] += qhist(c, this.p.l * this.iprev, this.p.l * this.i2, this.vprev); }
  /** the flux's derivative at current i (LoadCtx::integrate of L i): ag0 L i + its history */
  vl(c: Ctx, i: number) { return ag0(c) * this.p.l * i + qhist(c, this.p.l * this.iprev, this.p.l * this.i2, this.vprev); }
  accept(c: Ctx) {
    const i = c.x[this.br], v = this.vl(c, i);
    this.i2 = this.iprev;
    this.iprev = i; this.vprev = v; this.pinI[0] = i; this.pinI[1] = -i;
  }
  /** passive.rs Ind: the flux L i and the voltage across the inductance (without the DCR drop) */
  lte(c: Ctx, o: LteRec) {
    const i = c.dc ? this.iprev : c.x[this.br];
    recState(c, o, this.p.l * i, c.dc ? 0 : this.vl(c, i), true);
  }
  save() { return [this.iprev, this.vprev, this.i2]; }
  restore(s: any) { if (Array.isArray(s)) { this.iprev = s[0]; this.vprev = s[1]; if (s.length >= 3) this.i2 = s[2]; } else if (typeof s === 'number') this.iprev = s; }
}
class Xfmr extends Dev {
  spec: ParamSpec = { lp: { def: 1e-3, gt: 0 }, ratio: { def: 1, gt: 0 }, k: { def: 0.999, min: 0, max: 0.99999 } };
  nBranch = 2;
  i1 = 0; i2 = 0;
  L1 = 0; L2 = 0; M = 0;
  // passive.rs Xfmr: the fluxes f1 = L1 i1 + M i2 and f2 = M i1 + L2 i2 are integration states (trapezoidal by the engine's
  // rule; this model was backward Euler), and a winding resistance of 1 uOhm keeps DC well posed
  f1 = new JFlux(); f2 = new JFlux();
  setup() { this.L1 = this.p.lp; this.L2 = this.p.lp * this.p.ratio * this.p.ratio; this.M = this.p.k * Math.sqrt(this.L1 * this.L2); }
  stampA(c: Ctx) {
    const [p1, p2, s1, s2] = this.n.map(row), r1 = this.br, r2 = this.br + 1, k = this.f1.k(c), rw = 1e-6;
    at(c, p1, r1, 1); at(c, p2, r1, -1); at(c, s1, r2, 1); at(c, s2, r2, -1);
    at(c, r1, p1, 1); at(c, r1, p2, -1); at(c, r1, r1, -(k * this.L1 + rw)); at(c, r1, r2, -k * this.M);
    at(c, r2, s1, 1); at(c, r2, s2, -1); at(c, r2, r2, -(k * this.L2 + rw)); at(c, r2, r1, -k * this.M);
  }
  stampZ(c: Ctx) { c.z[this.br] += this.f1.hist(c); c.z[this.br + 1] += this.f2.hist(c); }
  flux(c: Ctx): [number, number] { const a = c.x[this.br], b = c.x[this.br + 1]; return [this.L1 * a + this.M * b, this.M * a + this.L2 * b]; }
  accept(c: Ctx) {
    this.i1 = c.x[this.br]; this.i2 = c.x[this.br + 1];
    const [a, b] = this.flux(c);
    this.f1.accept(c, a); this.f2.accept(c, b);
    this.pinI = [this.i1, -this.i1, this.i2, -this.i2];
  }
  lte(c: Ctx, o: LteRec) { const [a, b] = this.flux(c); this.f1.rec(c, o, a); this.f2.rec(c, o, b); }
  save() { return [this.i1, this.i2, this.f1.q, this.f1.v, this.f2.q, this.f2.v]; }
  restore(s: any) {
    if (!Array.isArray(s)) return;
    this.i1 = s[0]; this.i2 = s[1];
    if (s.length >= 6) [this.f1.q, this.f1.v, this.f2.q, this.f2.v] = s.slice(2, 6);
    else { this.f1.q = this.L1 * this.i1 + this.M * this.i2; this.f2.q = this.M * this.i1 + this.L2 * this.i2; this.f1.v = this.f2.v = 0; }
  }
}
class Switch extends Dev {
  spec: ParamSpec = { closed: { def: 1 }, ron: { def: 0.01, gt: 0 }, roff: { def: 1e9, gt: 0 } };
  g() { return this.p.closed ? 1 / this.p.ron : 1 / this.p.roff; }
  stampA(c: Ctx) { stG(c, this.n[0], this.n[1], this.g()); }
  accept(c: Ctx) { const i = (nv(c, this.n[0]) - nv(c, this.n[1])) * this.g(); this.pinI[0] = i; this.pinI[1] = -i; }
}
class Fuse extends Dev {
  spec: ParamSpec = { r: { def: undefined }, itrip: { def: undefined }, irated: { def: 1, gt: 0 }, i2t: { def: undefined }, imag: { def: undefined },
    k_body: { def: undefined }, tau_body: { def: undefined }, blown: { def: 0 }, replaced: { def: 0 }, r_hot: { def: undefined }, roff: { def: 1e9, gt: 0 }, t_arc: { def: 0, min: 0 } };
  blown = false;
  /** thermal.rs: the element's conductance follows an edge (1 closed, 0 open) over T_EDGE (1 us) or the arcing time t_arc,
   *  in log(g) between 1 / r_now and 1 / roff; r_now rises from r to r_hot x r (4) with the melting energy */
  edge = new Edge(1, 1e-6);
  rHot = 4;
  perStep = true;
  // Rust thermal.rs Fuse: a fuse with a variant follows its rating, irated, and its family (fuse_family): itrip
  // (very fast 1.6, fast 1.9, slow 1.9, breaker 1.3 x irated), melting I2t (0.15, 0.7, 6.5, 20 x irated^2), a time-lag
  // fuse's body node (k_body 0.3, tau_body 200 s); cold resistance 0.1 / irated^1.3; one thermal node: melting energy
  // W with tau = i2t / itrip^2 (never blows below itrip); without a variant (older documents) a fixed 10 mOhm that
  // blows at once above itrip (1 A). Replace fuse / Reset breaker counts `replaced` up: a blown fuse closes, cold.
  legacy = true; thermal = false; w = 0; wb = 0; i2 = 0; tau = 1; i2t = 1; imag = Infinity; k = 0; taub = 0;
  replaced: number | null = null; startsBlown = false;
  setup() {
    const v = this.part.variant, ir = this.p.irated;
    this.legacy = !v; this.thermal = v === 'thermal' || v === 'thermostat';
    const set = (k: string) => this.p[k] !== undefined && this.p[k] !== null;
    const fam = v === 'veryfast' ? [1.6, 0.15, 0, 0] : v === 'fast' ? [1.9, 0.7, 0, 0] : v === 'slow' ? [1.9, 6.5, 0.3, 200] : v === 'breaker' ? [1.3, 20, 0, 0] : [1.5, 20, 0, 0];
    if (!set('r')) this.p.r = this.legacy ? 0.01 : 0.1 / ir ** 1.3;
    if (!set('itrip')) this.p.itrip = this.legacy ? 1 : fam[0] * ir;
    this.i2t = set('i2t') ? this.p.i2t : fam[1] * ir * ir;
    this.tau = this.i2t / (this.p.itrip * this.p.itrip);
    this.imag = v === 'breaker' ? (set('imag') ? this.p.imag : 10 * ir) : Infinity;
    this.taub = set('tau_body') ? this.p.tau_body : fam[3];
    this.k = this.legacy || this.thermal || !(this.taub > 0) ? 0 : Math.min(0.95, Math.max(0, set('k_body') ? this.p.k_body : fam[2]));
    const rep = Number(this.p.replaced) || 0, sb = Number(this.p.blown) >= 0.5;
    const tr = this.p.t_arc > 1e-6 ? this.p.t_arc : 1e-6;
    if (this.replaced === null) { this.blown = sb; this.edge = new Edge(sb ? 0 : 1, tr); }
    // a blown fuse is closed by Replace fuse (`replaced` counted up) or by taking "Starts blown" off, not by any other edit of the part
    else if ((rep !== this.replaced || (this.startsBlown && !sb)) && this.blown) { this.blown = false; this.w = 0; this.wb = 0; this.i2 = 0; this.matrixChanged = true; this.edge = new Edge(1, tr); }
    this.edge.tr = tr;
    this.replaced = rep; this.startsBlown = sb;
    this.rHot = this.legacy ? 1 : this.p.r_hot ?? 4;
  }
  rNow() { return this.p.r * (1 + (this.rHot - 1) * Math.min(this.w / this.i2t, 1)); }
  /** the conductance at time t (thermal.rs g_at) */
  g(t: number) { const s = this.edge.value(t), lon = -Math.log(this.rNow()), loff = -Math.log(this.p.roff); return Math.exp(loff + s * (lon - loff)); }
  stampA(c: Ctx) { stG(c, this.n[0], this.n[1], this.g(c.t)); }
  nextBreakpoint(t: number) { return this.edge.nextBreakpoint(t); }
  /** element (w = C1 th1) and body (wb) after h s with the mean i^2 u as the source, exact two-node response */
  step2(h: number, u: number) {
    const k = this.k, f = 1 - k, c1 = this.tau, c2 = this.taub / k;
    const a11 = -1 / (c1 * f), a12 = 1 / (c1 * f), a21 = 1 / (c2 * f), a22 = -(1 / f + 1 / k) / c2;
    const d1 = this.w / c1 - u, d2 = this.wb - k * u, tr = a11 + a22, det = a11 * a22 - a12 * a21;
    const disc = Math.sqrt(Math.max(0, 0.25 * tr * tr - det)), l1 = 0.5 * tr + disc, l2 = 0.5 * tr - disc, dl = l1 - l2;
    const e1 = Math.exp(l1 * h), e2 = Math.exp(l2 * h);
    const m11 = (e1 * (a11 - l2) - e2 * (a11 - l1)) / dl, m12 = (e1 - e2) * a12 / dl, m21 = (e1 - e2) * a21 / dl, m22 = (e1 * (a22 - l2) - e2 * (a22 - l1)) / dl;
    this.w = c1 * (u + m11 * d1 + m12 * d2); this.wb = k * u + m21 * d1 + m22 * d2;
  }
  /** thermal.rs Fuse::event: the current over itrip (legacy), the melting energy reaching i2t or a breaker's magnetic trip */
  event(c: Ctx) {
    if (this.blown || this.thermal) return false;
    const i = (nv(c, this.n[0]) - nv(c, this.n[1])) * this.g(c.t);
    if (this.legacy) return Math.abs(i) > this.p.itrip;
    if (Math.abs(i) >= this.imag) return true;
    const s = [this.w, this.wb];
    this.heatStep(c, i * i);
    const w = this.w;
    this.w = s[0]; this.wb = s[1];
    return w >= this.i2t;
  }
  dcAccept(c: Ctx) {
    const i = (nv(c, this.n[0]) - nv(c, this.n[1])) * this.g(c.t);
    this.pinI[0] = i; this.pinI[1] = -i;
    if (this.blown || this.thermal || this.legacy) { this.i2 = this.blown ? 0 : i * i; return; }
    const w = this.tau * i * i;
    if (w >= this.i2t * (1 - 1e-9) || Math.abs(i) >= this.imag) {
      // thermal.rs: no steady state holds over the fusing current: the operating point is the instant the overload starts,
      // the element still cold, and the transient melts it after its I2t
      if (this.w !== 0 || this.wb !== 0) this.changed = true;
      this.w = 0; this.wb = 0;
    } else {
      if (Math.abs(w - this.w) > 1e-9 * this.i2t) this.changed = true;
      this.w = w; this.wb = this.k * i * i;
    }
    this.i2 = i * i;
  }
  heatStep(c: Ctx, i2: number) {
    const h = Math.max(0, c.dt);
    if (this.k > 0) this.step2(h, 0.5 * (this.i2 + i2));
    else { const d = Math.exp(-h / this.tau); this.w = this.w * d + 0.5 * (this.i2 + i2) * this.tau * (1 - d); }
  }
  accept(c: Ctx) {
    const i = (nv(c, this.n[0]) - nv(c, this.n[1])) * this.g(c.t);
    this.pinI[0] = i; this.pinI[1] = -i;
    if (this.thermal) return;
    // a blown element cools (thermal.rs: w with i^2 = 0)
    if (this.blown) { if (!this.legacy) { this.heatStep(c, 0); } this.i2 = 0; return; }
    const i2 = i * i;
    if (!this.legacy) this.heatStep(c, i2);
    this.i2 = i2;
    const blow = this.legacy ? Math.abs(i) > this.p.itrip : Math.abs(i) >= this.imag || this.w >= this.i2t * (1 - 1e-9);
    if (blow) {
      this.blown = true; this.matrixChanged = true; this.changed = true;
      this.edge.go(c.t, 0);
      this.events.push(this.legacy ? `${this.id} blew at ${Math.abs(i).toPrecision(3)} A (itrip ${this.p.itrip} A).`
        : `${this.id} ${this.part.variant === 'breaker' ? 'tripped' : 'blew'} at ${Math.abs(i).toPrecision(3)} A (I²t ${this.w.toPrecision(3)} A²s).`);
    }
  }
  save() { return [this.blown, this.w, this.i2, this.wb, this.replaced]; }
  restore(s: any) {
    if (Array.isArray(s)) {
      // a rebuild after Replace fuse (`replaced` counted up since the state was kept): the new fuse, cold
      if (s.length > 4 && s[4] !== this.replaced) return;
      this.blown = !!s[0]; this.w = +s[1] || 0; this.i2 = +s[2] || 0; this.wb = +s[3] || 0;
    } else this.blown = !!s;
    this.edge = new Edge(this.blown ? 0 : 1, this.edge.tr);
  }
  snap() { return [this.save(), this.edge.clone()]; }
  unsnap(s: any) { this.restore(s[0]); this.edge = s[1].clone(); }
  extra() { return { blown: this.blown ? 1 : 0, w: Math.min(1, this.w / this.i2t) }; }
}
class VSwitch extends Dev {
  spec: ParamSpec = { von: { def: 1 }, voff: { def: 0 }, ron: { def: 0.01, gt: 0 }, roff: { def: 1e9, gt: 0 }, hold: { def: 0, min: 0, max: 1 }, ic: { def: 0, min: 0, max: 1 } };
  /** the state of a switch with hysteresis (hold): on above von, off below voff, kept between them; null without hold */
  on: boolean | null = null;
  setup() { this.on = this.p.hold ? this.on ?? !!this.p.ic : null; }
  private held(c: Ctx): boolean | null {
    if (this.on === null) return null;
    const vc = nv(c, this.n[2]) - nv(c, this.n[3]);
    return vc > this.p.von ? true : vc < this.p.voff ? false : this.on;
  }
  event(c: Ctx) { return this.held(c) !== this.on; }
  save() { return this.on === null ? null : { on: this.on }; }
  restore(s: any) { if (this.on !== null && s && typeof s.on === 'boolean') this.on = s.on; }
  // passive.rs VSwitch: smooth in log(g) between voff and von, solved by Newton with the control voltage (its g and
  // dg/dvc in the same solve). The conductance used to be taken from the last accepted step, so the switch moved a step late.
  nl = true; iter = true;
  /** the voltages of the last linearisation (across, control) */
  lv = [NaN, NaN];
  /** (g, dg/dvc) at control voltage vc */
  g(vc: number): [number, number] {
    if (this.on !== null) return [1 / (this.on ? this.p.ron : this.p.roff), 0];
    let span = this.p.von - this.p.voff;
    if (Math.abs(span) < 1e-9) span = span + 1e-30 < 0 ? -1e-9 : 1e-9;
    const u = (vc - this.p.voff) / span, x = Math.max(0, Math.min(1, u)), sm = x * x * (3 - 2 * x);
    const ds = u >= 0 && u <= 1 ? 6 * u * (1 - u) / span : 0;
    const lon = -Math.log(this.p.ron), loff = -Math.log(this.p.roff);
    const g = Math.exp(loff + sm * (lon - loff));
    return [g, g * (lon - loff) * ds];
  }
  stampNL(c: Ctx) {
    const [a, b, cp, cn] = this.n;
    const vab = nv(c, a) - nv(c, b), vc = nv(c, cp) - nv(c, cn);
    const [g, dg] = this.g(vc), gm = dg * vab;
    stG(c, a, b, g);
    stGm(c, a, b, cp, cn, gm);
    stI(c, a, b, -gm * vc);
    this.lv = [vab, vc];
  }
  update(c: Ctx) {
    const vab = nv(c, this.n[0]) - nv(c, this.n[1]), vc = nv(c, this.n[2]) - nv(c, this.n[3]);
    // the Rust engine's Newton tolerance on both voltages: reltol 1e-3 of the larger value plus vntol 1 uV
    const d = Math.max(Math.abs(vab - this.lv[0]) / (1e-6 + 1e-3 * Math.max(Math.abs(vab), Math.abs(this.lv[0]))), Math.abs(vc - this.lv[1]) / (1e-6 + 1e-3 * Math.max(Math.abs(vc), Math.abs(this.lv[1]))));
    return d > 1 ? d : 0;
  }
  accept(c: Ctx) {
    const vab = nv(c, this.n[0]) - nv(c, this.n[1]), i = vab * this.g(nv(c, this.n[2]) - nv(c, this.n[3]))[0];
    this.pinI = [i, -i, 0, 0];
    const on = this.held(c);
    if (on !== this.on) { this.on = on; this.changed = true; }
  }
}

/* ------------------------------------------------------------ sources */
/** A periodic source whose frequency (or period) is edited while running goes on from where it is in its cycle: its time is
 *  shifted so the angle (or the place in the period) stays, the same as Rust Wave::continue_from. Never edited: shift 0. */
function retuneShift(p: Record<string, number>, shift: number, key: string, nv: number, t: number): number {
  const old = p[key];
  if (!(old > 0) || !(nv > 0) || old === nv || !isFinite(old + nv + t) || !(t > (p.delay || 0))) return shift;
  return key === 'freq' ? old * (t + shift) / nv - t : nv / old * (t + shift) - t;
}
/** The next corner of a pulse after t (sources.rs Wave::next_breakpoint, Pulse). */
function pulseBp(p: { delay: number; rise: number; fall: number; width: number; period: number }, t: number): number {
  const { delay, rise, fall, width, period } = p;
  if (t < delay) return delay;
  if (!(period > 0)) return Infinity;
  const base = delay + Math.floor((t - delay) / period) * period;
  for (const off of [0, rise, rise + width, rise + width + fall, period, period + rise]) { const b = base + off; if (b > t) return b; }
  return base + 2 * period;
}
/** The next corner of a PWL list after t (sources.rs Wave::next_breakpoint, Pwl). */
function pwlBp(pts: [number, number][], td: number, rep: number | undefined, t: number): number {
  const u = t - td, last = pts[pts.length - 1][0];
  if (rep !== undefined && u >= last) {
    const per = last - rep, base = last + Math.floor((u - last) / per) * per;
    for (const q of pts) { if (q[0] < rep) continue; const b = base + (q[0] - rep) + td; if (b > t && q[0] > rep) return b; }
    return base + per + td;
  }
  for (const q of pts) if (q[0] > u) return q[0] + td;
  return rep !== undefined ? last + td : Infinity;
}
/** The corners and the step limit of a function-generator shape (a pulse, or a sine from its delay on). */
const shapeBp = (sh: FuncShape, t: number) => (sh.kind === 'pulse' ? pulseBp(sh, t) : t < sh.delay ? sh.delay : Infinity);
const shapeMax = (sh: FuncShape) => (sh.kind === 'pulse' ? (sh.period > 0 ? sh.period : Infinity) : sh.freq > 0 ? 1 / (20 * sh.freq) : Infinity);
abstract class VSrc extends Dev {
  tshift = 0;
  retune(key: string, nv: number, t: number) { this.tshift = retuneShift(this.p, this.tshift, key, nv, t); }
  nBranch = 1;
  abstract value(t: number): number;
  /** series resistance `rs` of a real source (0 = ideal): v(+) - v(-) - rs i = V */
  rs() { const v = Number(this.part.p?.rs); return isFinite(v) && v > 0 ? v : 0; }
  stampA(c: Ctx) {
    const a = row(this.n[0]), b = row(this.n[1]), r = this.br;
    at(c, a, r, 1); at(c, r, a, 1); at(c, b, r, -1); at(c, r, b, -1);
    const rs = this.rs();
    if (rs) at(c, r, r, -rs);
  }
  stampZ(c: Ctx) { c.z[this.br] += this.value(c.t + this.tshift) * (c.sf ?? 1); }
  accept(c: Ctx) { const i = c.x[this.br]; this.pinI[0] = i; this.pinI[1] = -i; }
  /** the wave's own corner after its local time u (none for a DC source) */
  waveBp(_u: number): number { return Infinity; }
  nextBreakpoint(t: number) { return this.waveBp(t + this.tshift) - this.tshift; }
}
class Vdc extends VSrc { spec: ParamSpec = { v: { def: 5 } }; value() { return this.p.v; } }
// sine from `delay` on, holding its starting value before (Rust Wave::Sin)
const sinAt = (p: Record<string, number>, t: number) => p.theta
  ? p.offset + p.amp * Math.exp(-p.theta * Math.max(0, t - p.delay)) * Math.sin(2 * Math.PI * p.freq * Math.max(0, t - p.delay) + p.phase * Math.PI / 180)
  : p.offset + p.amp * Math.sin(2 * Math.PI * p.freq * Math.max(0, t - p.delay) + p.phase * Math.PI / 180);
const otherWave = (part: BscPart): string | null => { const w = part.p?.wave; return w === 'exp' || w === 'sffm' || w === 'am' ? w : null; };
/** sources.rs Wave breakpoints and step limits of a sine source: a sine's delay; an EXP's td1 and td2; SFFM / AM and a
 *  sine at 20 steps per period of their fastest frequency */
function sinBp(part: BscPart, p: Record<string, any>, u: number): number {
  const w = otherWave(part), q = part.p ?? {};
  if (w === 'exp') { const td1 = Math.max(0, Number(q.td1 ?? 0) || 0), td2 = Math.max(td1, q.td2 !== undefined ? Number(q.td2) : td1 + 1e-3); return td1 > u ? td1 : td2 > u ? td2 : Infinity; }
  if (w) return Infinity;
  return u < p.delay ? p.delay : Infinity;
}
function sinMax(part: BscPart, p: Record<string, any>): number {
  const w = otherWave(part), q = part.p ?? {}, f = (k: string, d: number) => (q[k] !== undefined && isFinite(Number(q[k])) ? Number(q[k]) : d);
  if (w === 'exp') return Infinity;
  if (w === 'sffm') { const fc = f('freq', 1e3); return fc > 0 ? 1 / (20 * Math.max(fc, f('fs', 100))) : Infinity; }
  if (w === 'am') { const fc = f('freq', 1e3); return fc > 0 ? 1 / (20 * Math.max(fc, f('fm', 100))) : Infinity; }
  return p.freq > 0 ? 1 / (20 * p.freq) : Infinity;
}
class Vsin extends VSrc {
  spec: ParamSpec = { amp: { def: 5 }, freq: { def: 50, min: 0, max: MAX_FREQ }, offset: { def: 0 }, phase: { def: 0 }, delay: { def: 0, min: 0 }, theta: { def: 0 } };
  value(t: number) { const w = otherWave(this.part); return w ? otherWaveAt(w, this.part.p ?? {}, t) : sinAt(this.p, t); }
  waveBp(u: number) { return sinBp(this.part, this.p, u); }
  maxStep() { return sinMax(this.part, this.p); }
}
function pulse(p: Record<string, number>, t: number) {
  const { v1, v2, delay, rise, fall, width, period } = p;
  if (t < delay) return v1;
  let u = t - delay;
  if (period > 0) u = u % period;
  if (u < rise) return v1 + (v2 - v1) * u / rise;
  if (u < rise + width) return v2;
  if (u < rise + width + fall) return v2 + (v1 - v2) * (u - rise - width) / fall;
  return v1;
}
class Vpulse extends VSrc {
  spec: ParamSpec = { v1: { def: 0 }, v2: { def: 5 }, delay: { def: 0, min: 0 }, rise: { def: 1e-9, gt: 0 }, fall: { def: 1e-9, gt: 0 }, width: { def: 5e-6, min: 0 }, period: { def: 1e-5, gt: 0 } };
  value(t: number) { return pulse(this.p, t); }
  waveBp(u: number) { return pulseBp(this.p as any, u); }
  maxStep() { return this.p.period; }
}
// function generator: the waveform comes from engine/funcgen.ts (shared with the inspector preview and the Rust engine)
const FUNC_SPEC = (current: boolean): ParamSpec => ({
  wave: { def: 'square', str: true }, levels: { def: 'from0', str: true }, freq: { def: 1e3, gt: 0, max: MAX_FREQ },
  [current ? 'ipp' : 'vpp']: { def: current ? 2e-3 : 5 }, offset: { def: 0 }, duty: { def: 0.5, min: 0 },
  rise: { def: 1e-9, min: 0 }, fall: { def: 1e-9, min: 0 }, phase: { def: 0 }, delay: { def: 0, min: 0 },
});
// plain wire: an inductor with series resistance, both from the geometry (engine/wiregeom.ts = Rust wireseg.rs)
class Wireseg extends Ind {
  spec: ParamSpec = { len: { def: 1, gt: 0 }, mm2: { def: undefined }, awg: { def: undefined }, d: { def: undefined }, material: { def: 'cu', str: true }, temp: { def: 20 }, l: { def: 1e-6 }, dcr: { def: 0 }, ic: { def: undefined } };
  setup() { const g = wireGeom(this.part.p ?? {}); if (g.ok) { this.p.l = g.l; this.p.dcr = g.r; } super.setup(); }
}
// rise / fall unset keep the generator's own defaults (sources.rs Wave::func: a square's 1 ns edges, a sawtooth's fall of
// period / 1000): the spec's 1 ns default made every sawtooth fall in 1 ns
class Vfunc extends VSrc {
  spec = FUNC_SPEC(false);
  private sh: FuncShape | null = null; private shp: unknown = null;
  // init() runs again after a live edit (the same p object): the shape is rebuilt then
  setup() { this.shp = null; }
  shape() { if (this.shp !== this.p) { this.shp = this.p; this.sh = funcShape({ ...this.part.p, ...this.p, wave: this.part.p?.wave, rise: this.part.p?.rise, fall: this.part.p?.fall }, this.part.variant); } return this.sh!; }
  value(t: number) { return shapeValue(this.shape(), t); }
  waveBp(u: number) { return shapeBp(this.shape(), u); }
  maxStep() { return shapeMax(this.shape()); }
}
function pwl(points: any, t: number): number {
  if (!Array.isArray(points) || !points.length) return 0;
  if (t <= points[0][0]) return +points[0][1];
  for (let i = 1; i < points.length; i++) {
    const [t1, v1] = points[i];
    if (t <= t1) { const [t0, v0] = points[i - 1]; return t1 > t0 ? v0 + (v1 - v0) * (t - t0) / (t1 - t0) : v1; }
  }
  return +points[points.length - 1][1];
}
class Vpwl extends VSrc {
  spec: ParamSpec = { points: { def: [[0, 0]], str: true }, td: { def: 0 }, r: { def: undefined } };
  private list: [number, number][] = [[0, 0]];
  private rep: number | undefined;
  setup() {
    const a = Array.isArray(this.p.points) ? this.p.points.filter((q: any) => Array.isArray(q) && q.length >= 2).map((q: any) => [+q[0], +q[1]] as [number, number]) : [];
    this.list = a.length ? a.sort((x: [number, number], y: [number, number]) => x[0] - y[0]) : [[0, 0]];
    this.rep = pwlRepeat(this.list, this.p.r);
  }
  value(t: number) { return pwl(this.list, pwlLocal(t, this.list, +this.p.td || 0, this.rep)); }
  waveBp(u: number) { return pwlBp(this.list, +this.p.td || 0, this.rep, u); }
}
class Battery extends Dev {
  spec: ParamSpec = { v: { def: undefined }, r: { def: undefined }, soc: { def: undefined }, cells: { def: undefined }, capacity_ah: { def: 2, gt: 0 }, r1: { def: undefined }, c1: { def: undefined } };
  // without a chemistry (variant): a fixed `v` (3.7 V) behind `r` (Rust: a voltage source). With one, board.rs Battery: the
  // open-circuit voltage of the chemistry table (or the part's `ocv` curve) at the state of charge, which the current
  // moves (capacity_ah), behind r and the polarisation network r1 || c1 (exact over a step); `v` pins the voltage.
  chem = false; r = 0.05; r1 = 0.02; c1 = 2000; capAs = 7200; soc = 0.8; socParam: number | undefined = undefined; vFixed: number | null = null;
  vp = 0; iAcc = 0; gLast = 0; emfLast = 0;
  setup() {
    const { v, soc, cells, r } = this.p, variant = this.part.variant;
    this.chem = variant !== undefined;
    this.r = Math.max(1e-4, r ?? batR(variant));
    if (!this.chem) { this.p.v = batteryVoc(variant, { v, soc, cells, ocv: this.part.p?.ocv }).v; this.p.r = this.r; return; }
    this.r1 = Math.max(0, this.p.r1 ?? 0.02); this.c1 = Math.max(0, this.p.c1 ?? 2000);
    this.capAs = this.p.capacity_ah * 3600;
    this.vFixed = v !== undefined && v !== null && v !== '' ? Number(v) : null;
    // a live edit of another key keeps the charge (board.rs update: only an edited soc sets it)
    const sp = soc ?? 0.8;
    if (sp !== this.socParam) { this.socParam = sp; this.soc = Math.min(1, Math.max(0, sp)); }
  }
  ocv(s: number) {
    if (this.vFixed !== null) return this.vFixed;
    const { cells } = this.p;
    return batteryVoc(this.part.variant, { soc: Math.min(1, Math.max(0, s)), cells, ocv: this.part.p?.ocv }).v;
  }
  decay(h: number) { const tau = this.r1 * this.c1; return h > 0 && tau > 0 ? Math.exp(-h / tau) : 0; }
  ge(c: Ctx) { const e = c.dc ? 0 : this.decay(c.dt); return [1 / (this.r + this.r1 * (1 - e)), e]; }
  // Norton equivalent: emf / r in parallel with r
  stampA(c: Ctx) { stG(c, this.n[0], this.n[1], this.chem ? this.ge(c)[0] : 1 / this.p.r); }
  stampZ(c: Ctx) {
    if (!this.chem) { stI(c, this.n[1], this.n[0], this.p.v * (c.sf ?? 1) / this.p.r); return; }
    const [g, e] = this.ge(c), emf = this.ocv(this.soc) * (c.sf ?? 1) + this.vp * e;
    this.gLast = g; this.emfLast = emf;
    stI(c, this.n[1], this.n[0], g * emf);
  }
  accept(c: Ctx) {
    if (!this.chem) { const i = (nv(c, this.n[0]) - nv(c, this.n[1]) - this.p.v) / this.p.r; this.pinI[0] = i; this.pinI[1] = -i; return; }
    // current into + (charging positive), of the solution's branch
    const i = (nv(c, this.n[0]) - nv(c, this.n[1]) - this.emfLast) * this.gLast, h = c.dt;
    const e = c.dc ? 0 : this.decay(h);
    this.vp = this.vp * e + i * this.r1 * (1 - e);
    if (!c.dc && h > 0 && this.vFixed === null) this.soc = Math.min(1, Math.max(0, this.soc + 0.5 * (i + this.iAcc) * h / this.capAs));
    this.iAcc = i;
    this.pinI[0] = i; this.pinI[1] = -i;
  }
  save() { return [this.soc, this.iAcc, this.vp]; }
  restore(s: any) { if (Array.isArray(s) && s.length >= 3) { [this.soc, this.iAcc, this.vp] = s; } }
  extra() { return this.chem ? { soc: this.soc } : null; }
}
abstract class ISrc extends Dev {
  tshift = 0;
  retune(key: string, nv: number, t: number) { this.tshift = retuneShift(this.p, this.tshift, key, nv, t); }
  abstract value(t: number): number;
  cur = 0;
  /** parallel (output) resistance `rp` of a real current source (0 = ideal) */
  rp() { const v = Number(this.part.p?.rp); return isFinite(v) && v > 0 ? v : 0; }
  stampA(c: Ctx) { const rp = this.rp(); if (rp) stG(c, this.n[0], this.n[1], 1 / rp); }
  // current leaves the + pin into the circuit: flows - -> + inside the source
  stampZ(c: Ctx) { this.cur = this.value(c.t + this.tshift) * (c.sf ?? 1); stI(c, this.n[1], this.n[0], this.cur); }
  waveBp(_u: number): number { return Infinity; }
  nextBreakpoint(t: number) { return this.waveBp(t + this.tshift) - this.tshift; }
  accept(c: Ctx) {
    const rp = this.rp(), ig = rp ? (nv(c, this.n[0]) - nv(c, this.n[1])) / rp : 0;
    this.pinI[0] = ig ? -this.cur + ig : -this.cur; this.pinI[1] = ig ? this.cur - ig : this.cur;
  }
}
class Idc extends ISrc { spec: ParamSpec = { i: { def: 1e-3 } }; value() { return this.p.i; } }
class Isin extends ISrc {
  spec: ParamSpec = { amp: { def: 1e-3 }, freq: { def: 50, min: 0, max: MAX_FREQ }, offset: { def: 0 }, phase: { def: 0 }, delay: { def: 0, min: 0 }, theta: { def: 0 } };
  value(t: number) { const w = otherWave(this.part); return w ? otherWaveAt(w, this.part.p ?? {}, t, true) : sinAt(this.p, t); }
  waveBp(u: number) { return sinBp(this.part, this.p, u); }
  maxStep() { return sinMax(this.part, this.p); }
}
class Vsquare extends VSrc {
  spec: ParamSpec = { vlo: { def: 0 }, vhi: { def: 5 }, freq: { def: 1e3, gt: 0, max: MAX_FREQ }, duty: { def: 0.5, min: 0 }, rise: { def: 1e-9, min: 0 }, fall: { def: 1e-9, min: 0 }, delay: { def: 0, min: 0 } };
  private sh: FuncShape | null = null; private shp: unknown = null;
  // rise / fall unset keep the 1 ns edge (the spec's default would otherwise count as set); init() runs again after a live edit
  setup() { this.shp = null; }
  shape() { if (this.shp !== this.p) { this.shp = this.p; this.sh = squareShape({ ...this.p, rise: this.part.p?.rise, fall: this.part.p?.fall }); } return this.sh!; }
  value(t: number) { return shapeValue(this.shape(), t); }
  waveBp(u: number) { return shapeBp(this.shape(), u); }
  maxStep() { return shapeMax(this.shape()); }
}
class Ifunc extends ISrc {
  spec = FUNC_SPEC(true);
  private sh: FuncShape | null = null; private shp: unknown = null;
  // init() runs again after a live edit (the same p object): the shape is rebuilt then
  setup() { this.shp = null; }
  shape() { if (this.shp !== this.p) { this.shp = this.p; this.sh = funcShape({ ...this.part.p, ...this.p, wave: this.part.p?.wave, rise: this.part.p?.rise, fall: this.part.p?.fall }, this.part.variant, true); } return this.sh!; }
  value(t: number) { return shapeValue(this.shape(), t); }
  waveBp(u: number) { return shapeBp(this.shape(), u); }
  maxStep() { return shapeMax(this.shape()); }
}
/** output limits of a controlled source (keys `lo` / `hi`: vmin vmax, or imin imax); null when it sets neither */
function outLimits(sp: Record<string, any>, lo: string, hi: string): [number, number] | null {
  const has = (k: string) => sp[k] !== undefined && sp[k] !== null && sp[k] !== '' && isFinite(Number(sp[k]));
  if (!has(lo) && !has(hi)) return null;
  const a = has(lo) ? Number(sp[lo]) : -Infinity, b = has(hi) ? Number(sp[hi]) : Infinity;
  return [Math.min(a, b), Math.max(a, b)];
}
class Vcvs extends Dev {
  spec: ParamSpec = { gain: { def: 1 } };
  nBranch = 1;
  lim: [number, number] | null = null; sat = 0;
  setup() { this.lim = outLimits(this.part.p ?? {}, 'vmin', 'vmax'); this.nl = this.iter = !!this.lim; }
  stampA(c: Ctx) {
    const [p, m, cp, cm] = this.n.map(row), r = this.br, g = this.p.gain;
    at(c, p, r, 1); at(c, m, r, -1);
    at(c, r, p, 1); at(c, r, m, -1);
    if (!this.lim) { at(c, r, cp, -g); at(c, r, cm, g); }
  }
  // limited: the gain terms (in range) or the bound (saturated) are chosen from the last iterate
  stampNL(c: Ctx) {
    const [, , cp, cm] = this.n.map(row), g = this.p.gain;
    if (this.sat === 0) { at(c, this.br, cp, -g); at(c, this.br, cm, g); } else c.z[this.br] += this.sat > 0 ? this.lim![1] : this.lim![0];
  }
  update(c: Ctx) {
    const lin = this.p.gain * (nv(c, this.n[2]) - nv(c, this.n[3]));
    const s = lin > this.lim![1] ? 1 : lin < this.lim![0] ? -1 : 0, d = s !== this.sat ? 1 : 0;
    this.sat = s;
    return d;
  }
  accept(c: Ctx) { const i = c.x[this.br]; this.pinI = [i, -i, 0, 0]; }
}
class Vccs extends Dev {
  spec: ParamSpec = { gm: { def: 1e-3 } };
  lim: [number, number] | null = null; sat = 0;
  setup() { this.lim = outLimits(this.part.p ?? {}, 'imin', 'imax'); this.nl = this.iter = !!this.lim; }
  stampA(c: Ctx) { if (!this.lim) stGm(c, this.n[0], this.n[1], this.n[2], this.n[3], this.p.gm); }
  stampNL(c: Ctx) {
    if (this.sat === 0) stGm(c, this.n[0], this.n[1], this.n[2], this.n[3], this.p.gm);
    else stI(c, this.n[0], this.n[1], this.sat > 0 ? this.lim![1] : this.lim![0]);
  }
  update(c: Ctx) {
    const lin = this.p.gm * (nv(c, this.n[2]) - nv(c, this.n[3]));
    const s = lin > this.lim![1] ? 1 : lin < this.lim![0] ? -1 : 0, d = s !== this.sat ? 1 : 0;
    this.sat = s;
    return d;
  }
  accept(c: Ctx) { let i = this.p.gm * (nv(c, this.n[2]) - nv(c, this.n[3])); if (this.lim) i = Math.min(this.lim[1], Math.max(this.lim[0], i)); this.pinI = [i, -i, 0, 0]; }
}
/** CCVS (H): V(+, −) = rt · I(sense); the sense port s+ -> s− is a 0 V branch (bs-engine sources.rs Ccvs). */
class Ccvs extends Dev {
  spec: ParamSpec = { rt: { def: 1000 } };
  nBranch = 2;
  stampA(c: Ctx) {
    const [p, m, sp, sm] = this.n.map(row), rs = this.br, ro = this.br + 1;
    at(c, sp, rs, 1); at(c, sm, rs, -1); at(c, rs, sp, 1); at(c, rs, sm, -1);
    at(c, p, ro, 1); at(c, m, ro, -1); at(c, ro, p, 1); at(c, ro, m, -1); at(c, ro, rs, -this.p.rt);
  }
  accept(c: Ctx) { const io = c.x[this.br + 1], is = c.x[this.br]; this.pinI = [io, -io, is, -is]; }
}
/** CCCS (F): gain · I(sense) flows into + through the part to − (as a VCCS); the sense port is a 0 V branch. */
class Cccs extends Dev {
  spec: ParamSpec = { gain: { def: 1 } };
  nBranch = 1;
  stampA(c: Ctx) {
    const [p, m, sp, sm] = this.n.map(row), rs = this.br, g = this.p.gain;
    at(c, sp, rs, 1); at(c, sm, rs, -1); at(c, rs, sp, 1); at(c, rs, sm, -1);
    at(c, p, rs, g); at(c, m, rs, -g);
  }
  accept(c: Ctx) { const is = c.x[this.br], i = this.p.gain * is; this.pinI = [i, -i, is, -is]; }
}
/* ------------------------------------------------------------ POLY sources (bs-engine devices/poly.rs) */
const SI: Record<string, number> = { f: 1e-15, p: 1e-12, n: 1e-9, u: 1e-6, 'µ': 1e-6, m: 1e-3, k: 1e3, meg: 1e6, g: 1e9, t: 1e12 };
/** The coefficients of a `poly` value: a list of numbers or text separated by spaces and commas (SI suffixes allowed). */
export function polyCoef(raw: unknown): number[] | null {
  const items = Array.isArray(raw) ? raw : typeof raw === 'string' ? raw.split(/[\s,;]+/).filter(Boolean) : typeof raw === 'number' ? [raw] : null;
  if (!items) return null;
  const out: number[] = [];
  for (const it of items) {
    let v = typeof it === 'number' ? it : NaN;
    if (typeof it === 'string') { const m = /^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(meg|[fpnuµmkgt])?$/i.exec(it.trim()); if (m) v = parseFloat(m[1]) * (m[2] ? SI[m[2].toLowerCase()] : 1); }
    if (!isFinite(v)) return null;
    out.push(v);
  }
  return out;
}
/** Exponents of the first `count` monomials of `dim` variables in ngspice's order. */
function polyTerms(dim: number, count: number): number[][] {
  const exps = (n: number, d: number): number[][] => {
    if (n === 1) return [[d]];
    const out: number[][] = [];
    for (let e = d; e >= 0; e--) for (const r of exps(n - 1, d - e)) out.push([e, ...r]);
    return out;
  };
  const out: number[][] = [];
  for (let d = 0; out.length < count; d++) out.push(...exps(dim, d));
  return out.slice(0, count);
}
const polyWants = (sp: Record<string, any>) => sp.poly !== undefined && sp.poly !== null && String(sp.poly).trim() !== '';
/** E, G, F, H with `poly` coefficients of one to four controls (the extra controls are the extra pin pairs): the output is the
 *  polynomial of the control voltages (E, G) or sense currents (F, H), linearised at the last iterate. */
class PolySrc extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true;
  coef: number[] = [];
  terms: number[][] = [];
  dim = 1;
  xl: number[] = [];
  g: number[] = [];
  c0 = 0;
  setup() {
    const t = this.part.type;
    this.dim = Math.max(1, Math.min(4, Math.floor((this.n.length - 2) / 2)));
    this.coef = polyCoef(this.part.p?.poly) ?? [];
    this.terms = polyTerms(this.dim, this.coef.length);
    this.xl = new Array(this.dim).fill(0);
    this.g = new Array(this.dim).fill(0);
    this.nBranch = (t === 'vcvs' ? 1 : t === 'vccs' ? 0 : t === 'cccs' ? this.dim : this.dim + 1);
  }
  private sensed() { return this.part.type === 'ccvs' || this.part.type === 'cccs'; }
  private volt() { return this.part.type === 'vcvs' || this.part.type === 'ccvs'; }
  private ctl(c: Ctx, k: number) { return this.sensed() ? c.x[this.br + k] : nv(c, this.n[2 + 2 * k]) - nv(c, this.n[3 + 2 * k]); }
  private eval(x: number[]) {
    let f = 0; this.g.fill(0);
    this.coef.forEach((cf, i) => {
      const e = this.terms[i];
      let t = cf; for (let k = 0; k < this.dim; k++) t *= Math.pow(x[k], e[k]);
      f += t;
      for (let k = 0; k < this.dim; k++) {
        if (!e[k]) continue;
        let d = cf * e[k] * Math.pow(x[k], e[k] - 1);
        for (let j = 0; j < this.dim; j++) if (j !== k) d *= Math.pow(x[j], e[j]);
        this.g[k] += d;
      }
    });
    return f;
  }
  stampA(c: Ctx) {
    const [p, m] = this.n.map(row);
    const ro = this.sensed() ? this.br + this.dim : this.br;
    if (this.volt()) { at(c, p, ro, 1); at(c, m, ro, -1); at(c, ro, p, 1); at(c, ro, m, -1); }
    if (this.sensed()) for (let k = 0; k < this.dim; k++) {
      const sp = row(this.n[2 + 2 * k]), sm = row(this.n[3 + 2 * k]), rs = this.br + k;
      at(c, sp, rs, 1); at(c, sm, rs, -1); at(c, rs, sp, 1); at(c, rs, sm, -1);
    }
  }
  stampNL(c: Ctx) {
    const f = this.eval(this.xl);
    const c0 = f - this.g.reduce((s, gk, k) => s + gk * this.xl[k], 0);
    const [p, m] = this.n.map(row);
    const ro = this.sensed() ? this.br + this.dim : this.br;
    if (this.volt()) c.z[ro] += c0; else stI(c, this.n[0], this.n[1], c0);
    for (let k = 0; k < this.dim; k++) {
      const gk = this.g[k];
      if (this.sensed()) {
        const rs = this.br + k;
        if (this.volt()) at(c, ro, rs, -gk); else { at(c, p, rs, gk); at(c, m, rs, -gk); }
      } else {
        const cp = row(this.n[2 + 2 * k]), cn = row(this.n[3 + 2 * k]);
        if (this.volt()) { at(c, ro, cp, -gk); at(c, ro, cn, gk); } else { at(c, p, cp, gk); at(c, p, cn, -gk); at(c, m, cp, -gk); at(c, m, cn, gk); }
      }
    }
  }
  update(c: Ctx) {
    let d = 0;
    for (let k = 0; k < this.dim; k++) { const x = this.ctl(c, k); d = Math.max(d, Math.abs(x - this.xl[k]) - 1e-9 - 1e-6 * Math.abs(x)); this.xl[k] = x; }
    return d > 0 ? d : 0;
  }
  accept(c: Ctx) {
    const x = Array.from({ length: this.dim }, (_, k) => this.ctl(c, k));
    const f = this.eval(x);
    const i = this.volt() ? c.x[this.br + (this.sensed() ? this.dim : 0)] : f;
    this.pinI = this.n.map(() => 0);
    this.pinI[0] = i; this.pinI[1] = -i;
    if (this.sensed()) for (let k = 0; k < this.dim; k++) { this.pinI[2 + 2 * k] = x[k]; this.pinI[3 + 2 * k] = -x[k]; }
  }
}

/** y of a stored curve (array of [x, y], any order) at x: linear, flat beyond the ends (Rust devices/curve.rs `Curve::at`) */
function curveAt(raw: unknown, x: number): number {
  const pts = (Array.isArray(raw) ? raw : []).filter((q: any) => Array.isArray(q) && isFinite(+q[0]) && isFinite(+q[1])).map((q: any) => [+q[0], +q[1]] as [number, number]).sort((a, b) => a[0] - b[0]);
  if (!pts.length) return NaN;
  if (x <= pts[0][0]) return pts[0][1];
  if (x >= pts[pts.length - 1][0]) return pts[pts.length - 1][1];
  let k = 1; while (pts[k][0] < x) k++;
  const [x0, y0] = pts[k - 1], [x1, y1] = pts[k];
  return y0 + ((x - x0) / (x1 - x0)) * (y1 - y0);
}
/** the temperature factor of an output voltage: 1 + 1e-6 (tc dT + tc2 dT^2), times the voltage-against-temperature curve (ics.rs Vref::read) */
function tempFactor(p: any): number {
  const dt = (p.temp ?? 25) - (p.tnom ?? 25);
  let tf = p.tc || p.tc2 ? 1 + 1e-6 * ((p.tc ?? 0) * dt + (p.tc2 ?? 0) * dt * dt) : 1;
  if (Array.isArray(p.vt_curve) && p.vt_curve.length) { const a = curveAt(p.vt_curve, p.temp ?? 25), b = curveAt(p.vt_curve, p.tnom ?? 25); if (b && isFinite(a) && isFinite(b)) tf *= a / b; }
  return tf;
}
class Vref extends Dev {
  spec: ParamSpec = {
    v: { def: 2.5 }, rout: { def: 0.1, gt: 0 }, tc: { def: 0 }, tc2: { def: 0 }, temp: { def: 25 }, tnom: { def: 25 }, vt_curve: { def: undefined, str: true },
    zka: { def: undefined, gt: 0 }, iref: { def: 0 }, vkmin: { def: 1 }, ikmin: { def: 1e-5, gt: 0 }, ilim: { def: undefined, gt: 0 },
  };
  veff() { return this.p.v * tempFactor(this.p); }
  // shunt variant (TL431 style: cathode, anode, ref): it sinks cathode -> anode until ref - anode = v (Rust ics.rs
  // Vref::shunt_currents). It used to be a 2.5 V source from cathode to anode, ignoring the ref divider.
  shunt = false;
  vka = 0; vra = 0;
  setup() { this.shunt = this.part.variant === 'shunt' && this.n.length >= 3; this.nl = this.iter = this.shunt; }
  /** cathode -> anode current and its derivatives against vka and vra */
  ika(vka: number, vra: number): [number, number, number] {
    const gm = this.p.zka ? 1 / this.p.zka : 50, x = gm * (vra - this.veff()), w = this.p.ikmin;
    const ps = x <= 0 ? 0 : x < w ? (x * x) / (2 * w) : x - 0.5 * w, dps = x <= 0 ? 0 : x < w ? x / w : 1;
    const s = 1 / (1 + Math.exp(-(vka - this.p.vkmin) / 0.1)), ds = (s * (1 - s)) / 0.1;
    const e = Math.exp(Math.min(-vka / 0.0259, 80)), rev = 1e-12 * (e - 1), drev = (-1e-12 * e) / 0.0259;
    // cathode current limit: x / (1 + (x / ilim)^4)^(1/4), slope (1 + u)^(-5/4)
    let f = ps * s, df = 1;
    if (this.p.ilim) { const u = Math.pow(f / this.p.ilim, 4); f = f / Math.pow(1 + u, 0.25); df = Math.pow(1 + u, -1.25); }
    return [f + 1e-9 * vka - rev, df * ps * ds + 1e-9 - drev, df * dps * gm * s];
  }
  stampA(c: Ctx) { if (!this.shunt) stG(c, this.n[0], this.n[1], 1 / this.p.rout); }
  stampZ(c: Ctx) {
    if (!this.shunt) stI(c, this.n[1], this.n[0], this.veff() * (c.sf ?? 1) / this.p.rout);
    else if (this.p.iref) stI(c, this.n[2], this.n[1], this.p.iref); // the ref pin draws its bias current, out of the anode
  }
  stampNL(c: Ctx) {
    if (!this.shunt) return;
    const [k, a, r] = this.n, [i, gk, gr] = this.ika(this.vka, this.vra);
    stG(c, k, a, gk);
    stGm(c, k, a, r, a, gr);
    stI(c, k, a, i - gk * this.vka - gr * this.vra);
  }
  update(c: Ctx) {
    if (!this.shunt) return 0;
    const [k, a, r] = this.n;
    const vka = nv(c, k) - nv(c, a), vra = nv(c, r) - nv(c, a);
    // the reverse diode: limit the step like a junction
    const lim = vka < 0 ? pnjlim(-vka, -this.vka, 0.0259, 0.6) : vka;
    const nk = vka < 0 ? -lim : lim, d = Math.max(Math.abs(nk - this.vka), Math.abs(vra - this.vra));
    this.vka = nk; this.vra = vra;
    return d > 1e-6 + 1e-4 * Math.max(Math.abs(nk), Math.abs(vra)) ? d : 0;
  }
  accept(c: Ctx) {
    if (this.shunt) {
      const [k, a, r] = this.n, [i] = this.ika(nv(c, k) - nv(c, a), nv(c, r) - nv(c, a));
      this.pinI[0] = i; this.pinI[1] = -i - this.p.iref; this.pinI[2] = this.p.iref;
      return;
    }
    const i = (nv(c, this.n[0]) - nv(c, this.n[1]) - this.veff()) / this.p.rout; this.pinI[0] = i; this.pinI[1] = -i;
  }
  save() { return [this.vka, this.vra]; }
  restore(s: any) { if (Array.isArray(s)) [this.vka, this.vra] = s; }
}

/* ------------------------------------------------------------ junctions */
/** The convergence tolerances of a device test (bs-engine num.rs conv_tol): reltol and abstol, the engine raises abstol to
 *  the KCL rows' round-off floor for a second try (engine.rs newton). */
export const CONV = { reltol: 1e-3, abstol: 1e-12 };
const MAX_EXP_ARG = 709;
/** semi.rs exp_c */
export const expc = (x: number) => Math.exp(Math.min(x, MAX_EXP_ARG));
/** The junction of a diode as semi/diode.rs (ngspice dioload.c, DIOtemp at 27 C): IS, N and the breakdown BV / IBV. */
export class Junction {
  is = 1e-14; nvt = VT; vcrit = 0.6; bv = Infinity;
  /** reverse current at v = -bv (SPICE IBV: the zener voltage is where the breakdown current reaches ibv) */
  ibv = 1e-3;
  /** diotemp.c: the breakdown voltage solved so the reverse current at -bv is ibv (tbv), Infinity without bv */
  tbv = Infinity;
  vd = 0;
  set(is: number, n: number, bv: number, ibv = 1e-3) {
    this.is = is; this.nvt = n * VT; this.bv = bv; this.ibv = ibv > 0 ? ibv : 1e-3;
    this.vcrit = this.nvt * Math.log(this.nvt / (Math.SQRT2 * is));
    this.tbv = Infinity;
    if (isFinite(bv)) {
      // diode.rs temp_update: cbv < total tbv0 / vt keeps bv, else 25 rounds of the fixed point xbv
      const total = is, cbv = this.ibv, vt = VT, nbv = n;
      if (cbv < total * bv / vt) this.tbv = bv;
      else {
        const tol = CONV.reltol * cbv;
        let xbv = bv - nbv * vt * Math.log(1 + cbv / total);
        for (let k = 0; k < 25; k++) {
          xbv = bv - nbv * vt * Math.log(cbv / total + 1 - xbv / vt);
          const xcbv = total * (Math.exp((bv - xbv) / (nbv * vt)) - 1 + xbv / vt);
          if (Math.abs(xcbv - cbv) <= tol) break;
        }
        this.tbv = xbv;
      }
    }
  }
  /** diode.rs load: the breakdown limiting below min(0, -tbv + 10 n vt), else pnjlim (with its reverse branch) */
  limit(vnew: number): number { return this.limitL(vnew)[0]; }
  limitL(vnew: number): [number, boolean] {
    if (isFinite(this.tbv) && vnew < Math.min(0, -this.tbv + 10 * this.nvt)) {
      const [vr, l] = pnjlimL(-(vnew + this.tbv), -(this.vd + this.tbv), this.nvt, this.vcrit);
      return [-(vr + this.tbv), l];
    }
    return pnjlimL(vnew, this.vd, this.nvt, this.vcrit);
  }
  /** current and conductance at v (diode.rs dc): the exponential above -3 n vt, the cubic tail below it, the breakdown
   *  exponential below -tbv; gmin across the junction in the current and the conductance (ngspice dioload.c cd + gmin vd:
   *  in the conductance alone a node held only by off junctions, between the LEDs of a string, had no defined voltage) */
  ig(v: number): [number, number] { this.igTo(v); return [this.gi, this.gg]; }
  /** ig() into gi, gg (no array: the Newton loop's stamps) */
  gi = 0; gg = 0;
  igTo(v: number) {
    const vte = this.nvt;
    let i: number, g: number;
    if (v >= -3 * vte) { const e = expc(v / vte); i = this.is * (e - 1); g = this.is * e / vte; }
    else if (!isFinite(this.tbv) || v >= -this.tbv) { let a = 3 * vte / (v * Math.E); a = a * a * a; i = -this.is * (1 + a); g = this.is * 3 * a / v; }
    else { const e = expc(-(this.tbv + v) / vte); i = -this.is * e; g = this.is * e / vte; }
    this.gi = i + 1e-12 * v; this.gg = g + 1e-12;
  }
}
/** The junction of a `diode` on the diode.rs model: dc() for the current, the breakdown limiting on NBV vt, vcrit from
 *  the temperature-adjusted saturation currents */
class ModelJunction extends Junction {
  nvtb: number;
  constructor(readonly md: DioModel, readonly T: DioT) {
    super();
    this.is = T.tsat + T.tsatsw; this.nvt = md.n * T.vt; this.nvtb = (md.nbv ?? md.n) * T.vt;
    this.vcrit = T.tvcrit; this.tbv = T.tbv ?? Infinity; this.bv = md.bv ?? Infinity; this.ibv = md.ibv;
  }
  limitL(vnew: number): [number, boolean] {
    if (isFinite(this.tbv) && vnew < Math.min(0, -this.tbv + 10 * this.nvtb)) {
      const [vr, l] = pnjlimL(-(vnew + this.tbv), -(this.vd + this.tbv), this.nvtb, this.vcrit);
      return [-(vr + this.tbv), l];
    }
    return pnjlimL(vnew, this.vd, this.nvt, this.vcrit);
  }
  igTo(v: number) { const [i, g] = this.md.dc(this.T, v, 1e-12); this.gi = i; this.gg = g; }
}
class Diode extends Dev {
  spec: ParamSpec = { is: { def: 1e-14, gt: 0 }, n: { def: 1, gt: 0 }, rs: { def: 0, min: 0 }, bv: { def: Infinity, gt: 0 }, ibv: { def: 1e-3 }, cj0: { def: 0 }, tt: { def: 0 } };
  nl = true; iter = true;
  j = new Junction();
  vlast = 0;
  /** datasheet reverse leakage `ir` (A): the Rust engine uses the recombination current ISR, flat in reverse; here the same flat
   *  current, smoothed over 3 Vt, as an extra junction branch */
  gleak = 0;
  setup() {
    const sp = this.part.p ?? {};
    let is = this.p.is;
    // datasheet Vf at a test current sets IS when it is not given (devices/semi/datasheet.rs); the LED does its own in Led.setup
    if (this.part.type === 'diode' && sp.is === undefined && sp.js === undefined && Number(sp.vf) > 0) {
      const it = Number(sp.if_test) > 0 ? Number(sp.if_test) : 0.01, vj = Number(sp.vf) - it * (this.p.rs || 0);
      if (vj > 0) is = it / (Math.exp(vj / (this.p.n * VT)) - 1);
    }
    this.gleak = this.part.type === 'diode' && Number(sp.ir) > 0 ? Number(sp.ir) : 0;
    this.j.set(is, this.p.n, this.p.bv, this.p.ibv);
    this.nInternal = this.p.rs > 0 ? 1 : 0;
    this.md = null; this.T = null;
    if (this.part.type === 'diode') {
      // the whole ngspice level-1 diode of diode.rs (temperature, area, multiplier, ISR, IKF, sidewall, tunnelling)
      this.md = DioModel.from(sp, is, this.p.n, this.p.rs);
      this.T = this.md.tempUpdate(CONV.reltol);
      const vd = this.j.vd;
      this.j = new ModelJunction(this.md, this.T);
      this.j.vd = vd;
      this.rr = this.md.revrec(this.T);
      this.nInternal = (this.md.rs !== 0 ? 1 : 0) + (this.rr ? 1 : 0);
      this.qv = NaN;
      return;
    }
    // junction charge (semi/diode.rs, SPICE): depletion cjo, vj, m with the linear extension above fc vj, diffusion tt i(v)
    const num = (k: string[], d: number) => { for (const x of k) { const v = Number(sp[x]); if (sp[x] !== undefined && sp[x] !== null && isFinite(v)) return v; } return d; };
    this.cjo = Math.max(0, num(['cjo', 'cj0', 'cj'], 0)); this.vjn = Math.max(0.01, num(['vj', 'pb'], 1));
    this.mj = Math.min(0.9, Math.max(0.01, num(['m', 'mj'], 0.5))); this.fcj = Math.min(0.95, Math.max(0, num(['fc'], 0.5)));
    this.tt = Math.max(0, Number(this.p.tt) || 0);
    this.qv = NaN;
  }
  /** the junction capacitance and transit time (D49: without them a bridge's AC nodes, held only by the reverse-biased
   *  junctions, sat 38 to 41 % of their range away from the WASM engine's) */
  cjo = 0; vjn = 1; mj = 0.5; fcj = 0.5; tt = 0;
  /** the diode.rs model of a `diode` and its temperature-adjusted values (null: the LED's own junction) */
  md: DioModel | null = null; T: DioT | null = null;
  /** soft reverse recovery (diode.rs, VP): the node QP after the anode' node, its TT charge state */
  rr = false; qps = new JCapState();
  qpN() { return this.internal[this.md && this.md.rs !== 0 ? 1 : 0]; }
  /** the reverse-recovery current (1 - VP) / TT * (TT / VP cd - vqp / VP) at junction current cd */
  irr(cd: number, vqp: number) { const T = this.T!, vp = this.md!.vp; return (1 - vp) / T.ttt * (T.ttt / vp * cd - vqp / vp); }
  qs = new JCapState();

  /** junction charge and capacitance at v */
  qc(v: number): [number, number] { this.qcTo(v); return [this.qq, this.qcap]; }
  /** qc() into qq, qcap */
  qq = 0; qcap = 0;
  qcTo(v: number) {
    // with soft reverse recovery the diffusion charge is the QP node's
    if (this.md && this.T) { if (this.rr) [this.qq, this.qcap] = this.md.charge(this.T, v, 0, 0); else { this.j.igTo(v); [this.qq, this.qcap] = this.md.charge(this.T, v, this.j.gi, this.j.gg); } return; }
    let q = 0, cap = 0;
    if (this.cjo > 0) {
      const { vjn: vj, mj: m, fcj: fc, cjo } = this;
      if (v < fc * vj) { const a = 1 - v / vj; q = cjo * vj / (1 - m) * (1 - Math.pow(a, 1 - m)); cap = cjo * Math.pow(a, -m); }
      else {
        const f1 = vj / (1 - m) * (1 - Math.pow(1 - fc, 1 - m)), f2 = Math.pow(1 - fc, 1 + m), f3 = 1 - fc * (1 + m), v0 = fc * vj;
        q = cjo * (f1 + (f3 * (v - v0) + m / (2 * vj) * (v * v - v0 * v0)) / f2); cap = cjo / f2 * (f3 + m * v / vj);
      }
    }
    if (this.tt > 0) { this.j.igTo(v); const i = this.j.gi, g = this.j.gg; q += this.tt * i; cap += this.tt * g; }
    this.qq = q; this.qcap = cap;
  }
  hasQ() { return this.md ? this.md.hasCharge() : this.cjo > 0 || this.tt > 0; }
  /** the charge at the last accepted voltage, computed once per voltage (the step's Newton iterations all need it) */
  qv = NaN; qp = 0; capLin = 0;
  qPrev() { if (!Object.is(this.qv, this.qs.v)) { this.qv = this.qs.v; this.qp = this.qc(this.qs.v)[0]; } return this.qp; }
  ja() { return this.nInternal ? this.internal[0] : this.n[0]; }
  stampA(c: Ctx) {
    if (this.nInternal) stG(c, this.n[0], this.internal[0], this.T ? this.T.gspr : 1 / this.p.rs);
  }
  /** the junction current (with the leakage and the charge current) and its conductance the last stamps linearised at
   *  this.j.vd (diode.rs load: cd, gd, which DIOconvTest reads) */
  cdL = 0; gdL = 0;
  /** the QP voltage of the last stamps and the junction current's slope in it (diode.rs converged) */
  vqpL = 0; gqL = 0;
  stampNL(c: Ctx) {
    this.j.igTo(this.j.vd);
    const i = this.j.gi, g = this.j.gg;
    let cd = i, gd = g;
    if (this.gleak) {
      // -ir (1 - exp(v / 3 vt)) for v < 0
      const v = Math.min(0, this.j.vd), e = Math.exp(v / (3 * this.j.nvt)), il = -this.gleak * (1 - e), gl = this.gleak * e / (3 * this.j.nvt);
      stG(c, this.ja(), this.n[1], gl);
      stI(c, this.ja(), this.n[1], il - gl * this.j.vd);
      cd += il; gd += gl;
    }
    stG(c, this.ja(), this.n[1], g);
    stI(c, this.ja(), this.n[1], i - g * this.j.vd);
    if (this.hasQ()) {
      this.qcTo(this.j.vd);
      const q = this.qq, cap = this.qcap, k = this.qs.k(c);
      stG(c, this.ja(), this.n[1], k * cap);
      this.capLin = cap;
      const iq = k * q + this.qs.hist(c, this.qPrev());
      stI(c, this.ja(), this.n[1], iq - k * cap * this.j.vd);
      cd += iq; gd += k * cap;
    }
    if (this.rr) {
      // diode.rs load, ngspice 47 VP: vqp / VP + d(TT vqp)/dt = TT / VP cd(vd) at the node QP, and (1 - VP) / TT (TT / VP cd
      // - vqp / VP) more junction current (cd, g: the junction's own current and conductance at this.j.vd)
      const T = this.T!, vp = this.md!.vp, qp = this.qpN(), tt = T.ttt, fac = tt / vp, grr = 1 / vp, gain = (1 - vp) / tt;
      // the DC point (the operating point's pseudo-transient included) has no charge on QP: vqp = TT cd exactly (diode.rs
      // integrate in DC), else the steps of the pseudo-transient leave a QP current that the gain (1 - VP) / (TT VP) turns
      // into junction current (a bridge's operating point moved with VP, and failed at 10 V reverse)
      const kq = c.dc ? 0 : this.qps.k(c);
      stG(c, qp, 0, grr + kq * tt);
      if (!c.dc) stI(c, qp, 0, this.qps.hist(c, tt * this.qps.v));
      // fac cd(vd) into QP, linearised at vd
      stGm(c, 0, qp, this.ja(), this.n[1], fac * g);
      stI(c, 0, qp, fac * (i - g * this.j.vd));
      // the reverse-recovery current from anode' to the cathode; none at a DC point (there it is (1 - VP) / TT times the QP
      // row's own residual: stamped, its gain (1 - VP) / (TT VP^2), 6e7 S at VP 0.1, kept a bridge's operating point from
      // converging)
      if (!c.dc) {
        const g1 = gain * fac * g;
        stG(c, this.ja(), this.n[1], g1);
        stGm(c, this.ja(), this.n[1], qp, 0, -gain * grr);
        stI(c, this.ja(), this.n[1], gain * fac * (i - g * this.j.vd));
        const vqp = nv(c, qp);
        cd += this.irr(i, vqp); gd += g1;
        this.vqpL = vqp; this.gqL = -gain * grr;
      } else { this.vqpL = nv(c, qp); this.gqL = 0; }
    }
    this.cdL = cd; this.gdL = gd;
  }
  rust = true;
  /** diode.rs load: the junction voltage at the solution, limited against the last load's (pnjlim with its reverse branch,
   *  the breakdown limiting below min(0, -tbv + 10 n vt)); the first iteration of a time point takes it as it is */
  limitLoad(c: Ctx, pred: boolean) {
    const vd = nv(c, this.ja()) - nv(c, this.n[1]);
    if (pred) this.j.vd = vd;
    const [v, lim] = this.j.limitL(vd);
    this.j.vd = v;
    return lim;
  }
  /** ngspice DIOconvTest (diode.rs converged): the current predicted at the solution from the last linearisation is within
   *  reltol of the stamped one, plus abstol */
  converged(c: Ctx) {
    const vd = nv(c, this.ja()) - nv(c, this.n[1]);
    let cdhat = this.cdL + this.gdL * (vd - this.j.vd);
    // the QP node moves the reverse-recovery current too (diode.rs converged)
    if (this.rr) cdhat += this.gqL * (nv(c, this.qpN()) - this.vqpL);
    return Math.abs(cdhat - this.cdL) <= CONV.reltol * Math.max(Math.abs(cdhat), Math.abs(this.cdL)) + CONV.abstol;
  }
  accept(c: Ctx) {
    const v = nv(c, this.ja()) - nv(c, this.n[1]);
    const [i0] = this.j.ig(v);
    let i = this.gleak ? i0 - this.gleak * (1 - Math.exp(Math.min(0, v) / (3 * this.j.nvt))) : i0;
    if (this.hasQ()) { this.qs.accept(c, this.qc(v)[0], this.qPrev(), v); i += this.qs.i; }
    if (this.rr) {
      const vqp = nv(c, this.qpN()), tt = this.T!.ttt;
      if (!c.dc) i += this.irr(i0, vqp);
      if (c.dc) { this.qps.v = vqp; this.qps.i = 0; this.qps.q2 = tt * vqp; } else this.qps.accept(c, tt * vqp, tt * this.qps.v, vqp);
    }
    this.pinI[0] = i; this.pinI[1] = -i;
  }
  lte(c: Ctx, o: LteRec) {
    if (!this.hasQ()) return;
    const v = nv(c, this.ja()) - nv(c, this.n[1]);
    this.qs.rec(c, o, this.qc(v)[0], this.qPrev());
    if (this.rr) { const tt = this.T!.ttt; this.qps.rec(c, o, tt * nv(c, this.qpN()), tt * this.qps.v); }
  }
  save() { return this.rr ? [this.j.vd, this.qs.v, this.qs.i, this.qps.v, this.qps.i, this.qps.q2] : this.hasQ() ? [this.j.vd, this.qs.v, this.qs.i] : this.j.vd; }
  restore(s: any) {
    if (typeof s === 'number') this.j.vd = s;
    else if (Array.isArray(s)) { this.j.vd = s[0]; this.qs.v = s[1]; this.qs.i = s[2]; if (s.length >= 6) { this.qps.v = s[3]; this.qps.i = s[4]; this.qps.q2 = s[5]; } }
  }
  nlDesc(c: Ctx) { return `anode ${nv(c, this.n[0]).toFixed(3)} V, cathode ${nv(c, this.n[1]).toFixed(3)} V`; }
}
/** LED IS, N, RS by colour when not set (about 1.9 / 2.0 / 2.2 / 3.2 V at 20 mA; Rust DiodeModel::from_part). */
function ledDefaults(color: unknown): [number, number, number] {
  switch (String(color ?? 'red').toLowerCase()) {
    case 'orange': case 'yellow': case 'amber': return [1e-19, 1.9, 2];
    case 'green': return [1e-20, 2.0, 2];
    case 'blue': case 'white': case 'uv': case 'violet': case 'pink': return [1e-22, 2.6, 2];
    case 'ir': case 'infrared': return [1e-16, 1.6, 1];
    default: return [1e-18, 1.9, 2];
  }
}
class Led extends Diode {
  spec: ParamSpec = { is: { def: 1e-18, gt: 0 }, n: { def: 1.9, gt: 0 }, rs: { def: 2, min: 0 }, color: { def: 'red', str: true }, bv: { def: Infinity, gt: 0 } };
  setup() {
    // a white or blue LED is not a red one: the colour picks the defaults of the parameters left unset
    const [is, n, rs] = ledDefaults(this.p.color), src = this.part.p || {};
    const unset = (k: string) => src[k] === undefined || src[k] === null || src[k] === '';
    if (unset('is')) this.p.is = is;
    if (unset('n')) this.p.n = n;
    if (unset('rs')) this.p.rs = rs;
    // datasheet Vf at a test current, or the IV curve, sets IS (and N) when IS is not given (devices/semi/datasheet.rs)
    if (unset('is') && unset('js')) {
      const rsv = Number(this.p.rs) || 0;
      const pts = pcurveOf(src, 'iv').filter(q => q[1] > 0).map(q => [q[0] - q[1] * rsv, Math.log(q[1])]);
      if (pts.length >= 2) {
        const nn = pts.length, mx = pts.reduce((a, q) => a + q[0], 0) / nn, my = pts.reduce((a, q) => a + q[1], 0) / nn;
        if (!unset('n')) this.p.is = Math.exp(pts.reduce((a, q) => a + q[1] - q[0] / (this.p.n * VT), 0) / nn);
        else {
          const sxx = pts.reduce((a, q) => a + (q[0] - mx) ** 2, 0), sxy = pts.reduce((a, q) => a + (q[0] - mx) * (q[1] - my), 0);
          if (sxx > 0 && sxy > 0) { const b = sxy / sxx; this.p.n = 1 / (b * VT); this.p.is = Math.exp(my - b * mx); }
        }
      } else if (Number(src.vf) > 0) {
        const it = Number(src.if_test) > 0 ? Number(src.if_test) : 0.02, vj = Number(src.vf) - it * rsv;
        if (vj > 0) this.p.is = it / (Math.exp(vj / (this.p.n * VT)) - 1);
      }
    }
    super.setup();
  }
}

/** ngspice bjtload.c jdiode as bs-engine bjt.rs: exponential above -3 nVt, the cubic reverse tail below. */
function bjtDiode(v: number, is: number, vtn: number): [number, number] {
  if (v >= -3 * vtn) { const e = Math.exp(Math.min(v / vtn, 80)); return [is * (e - 1), is * e / vtn]; }
  let a = 3 * vtn / (v * Math.E); a = a * a * a;
  return [-is * (1 + a), is * 3 * a / v];
}
/** Depletion charge and capacitance of a junction (bjt.rs: SPICE with the linear extension above fc pot). */
function depletion(v: number, cz: number, pot: number, mj: number, fc: number): [number, number] {
  if (!(cz > 0)) return [0, 0];
  const fv = fc * pot;
  if (v < fv) { const arg = 1 - v / pot, sarg = Math.exp(-mj * Math.log(arg)); return [pot * cz * (1 - arg * sarg) / (1 - mj), cz * sarg]; }
  const f1 = pot * (1 - Math.pow(1 - fc, 1 - mj)) / (1 - mj), f2 = Math.pow(1 - fc, 1 + mj), f3 = 1 - fc * (1 + mj);
  return [cz * f1 + cz / f2 * (f3 * (v - fv) + (mj / (2 * pot)) * (v * v - fv * fv)), cz / f2 * (f3 + mj * v / pot)];
}
class Bjt extends Dev {
  // The Gummel-Poon subset of the Rust engine (devices/semi/bjt.rs, ngspice bjtload.c) at the nominal temperature:
  // IS, BF, BR, NF, NR, VAF, VAR, IKF, IKR, ISE / NE, ISC / NC, RB, RE, RC, depletion charges CJE / VJE / MJE and
  // CJC / VJC / MJC with FC, transit times TF and TR, gmin across both junctions. The JS model before had no Early
  // effect, no high injection, no series resistances and constant junction capacitances (VAF is set on 90 of the 106
  // example transistors).
  spec: ParamSpec = {
    is: { def: 1e-14, gt: 0 }, bf: { def: 100, gt: 0 }, br: { def: 1, gt: 0 }, nf: { def: 1, gt: 0 }, nr: { def: 1, gt: 0 },
    vaf: { def: Infinity, gt: 0 }, var: { def: Infinity, gt: 0 }, ikf: { def: Infinity, gt: 0 }, ikr: { def: Infinity, gt: 0 },
    ise: { def: 0, min: 0 }, ne: { def: 1.5, gt: 0 }, isc: { def: 0, min: 0 }, nc: { def: 2, gt: 0 },
    rb: { def: 0, min: 0 }, re: { def: 0, min: 0 }, rc: { def: 0, min: 0 },
    cje: { def: 0, min: 0 }, vje: { def: 0.75, gt: 0 }, mje: { def: 0.33, min: 0 }, cjc: { def: 0, min: 0 }, vjc: { def: 0.75, gt: 0 }, mjc: { def: 0.33, min: 0 },
    fc: { def: 0.5, min: 0 }, tf: { def: 0, min: 0 }, tr: { def: 0, min: 0 },
    // variant prebias (DTC114 / MMUN2211, DEVICES_EXT.md): R1 in the base lead, R2 from the inner base to the emitter
    r1: { def: 10e3, min: 0 }, r2: { def: 10e3, min: 0 },
  };
  nl = true; iter = true;
  pol = 1;
  /** variant prebias as bjt.rs PreBias: the transistor's base is an inner node behind R1 (rb not used), R2 (0 = none)
   *  from it to the emitter pin. The JS model ran the plain transistor, without either resistor (the 1.6 parity run). */
  pb = false; g1 = 0; g2 = 0;
  be = new Junction(); bc = new Junction();
  cbe = new JCapState(); cbc = new JCapState();
  ivaf = 0; ivar = 0; iikf = 0; iikr = 0;
  /** ISE / ISC in amperes: a value above 1e-4 is a multiplier of IS (SPICE2 C2 / C4; PSpice and ngspice-47 read it so),
   *  as bjt.rs leak_be / leak_bc. The JS model took 10.9 (`C2=10.9`, SDT13305) as 10.9 A: 4.7 A collector current at
   *  IB = 100 uA where WASM and ngspice give 1.24 mA (AT1). */
  ise = 0; isc = 0;
  /** charges at the last accepted point (polarity frame) */
  qprev: [number, number] = [0, 0];
  setup() {
    this.pol = this.part.type === 'pnp' ? -1 : 1;
    const inv = (x: number) => (Number.isFinite(x) && x !== 0 && Math.abs(x) < 1e30 ? 1 / x : 0);
    this.ivaf = inv(this.p.vaf); this.ivar = inv(this.p.var); this.iikf = inv(this.p.ikf); this.iikr = inv(this.p.ikr);
    // SPICE2's names C2 / C4 for ISE / ISC (bjt.rs r.or(&["ise", "c2"]), r.or(&["isc", "c4"]): the first key the part has)
    const raw = this.part.p ?? {}, has = (k: string) => raw[k] !== undefined && raw[k] !== null && !(typeof raw[k] === 'string' && !raw[k].trim());
    const alias = (k: string, a: string) => { if (has(k) || !has(a)) return this.p[k]; const v = typeof raw[a] === 'number' ? raw[a] : engineValue(String(raw[a]), this.part.type, k); return Number.isFinite(v) && v >= 0 ? v : this.p[k]; };
    const ise = alias('ise', 'c2'), isc = alias('isc', 'c4');
    this.ise = ise > 1e-4 ? ise * this.p.is : ise;
    this.isc = isc > 1e-4 ? isc * this.p.is : isc;
    this.p.fc = Math.min(this.p.fc, 0.9999);
    this.be.set(this.p.is, this.p.nf, Infinity); this.bc.set(this.p.is, this.p.nr, Infinity);
    this.vcritB = VT * Math.log(VT / (Math.SQRT2 * this.p.is));
    this.pb = this.part.variant === 'prebias';
    if (this.pb) { this.g1 = 1 / Math.max(this.p.r1, 1e-3); this.g2 = this.p.r2 > 0 ? 1 / this.p.r2 : 0; }
    this.nInternal = (this.p.rc > 0 ? 1 : 0) + (this.p.rb > 0 && !this.pb ? 1 : 0) + (this.p.re > 0 ? 1 : 0) + (this.pb ? 1 : 0);
  }
  /** the intrinsic collector, base and emitter (internal nodes behind RC, RB, RE) */
  nodes(): [number, number, number] {
    let k = 0;
    const c = this.p.rc > 0 ? this.internal[k++] : this.n[0];
    const b = this.pb ? -1 : this.p.rb > 0 ? this.internal[k++] : this.n[1];
    const e = this.p.re > 0 ? this.internal[k++] : this.n[2];
    return [c, this.pb ? this.internal[k] : b, e];
  }
  /** bjt.rs eval: collector and base currents, their derivatives and the charges at the junction voltages (polarity frame) */
  op(vbe: number, vbc: number) {
    const p = this.p, gmin = 1e-12;
    const [cbe, gbe] = bjtDiode(vbe, p.is, p.nf * VT);
    let [cben, gben] = this.ise > 0 ? bjtDiode(vbe, this.ise, p.ne * VT) : [0, 0];
    gben += gmin; cben += gmin * vbe;
    const [cbc, gbc] = bjtDiode(vbc, p.is, p.nr * VT);
    let [cbcn, gbcn] = this.isc > 0 ? bjtDiode(vbc, this.isc, p.nc * VT) : [0, 0];
    gbcn += gmin; cbcn += gmin * vbc;
    const q1 = 1 / (1 - this.ivaf * vbc - this.ivar * vbe);
    let qb: number, dqbdve: number, dqbdvc: number;
    if (this.iikf === 0 && this.iikr === 0) { qb = q1; dqbdve = q1 * qb * this.ivar; dqbdvc = q1 * qb * this.ivaf; }
    else {
      const q2 = this.iikf * cbe + this.iikr * cbc, arg = Math.max(1 + 4 * q2, 0), sq = arg !== 0 ? Math.sqrt(arg) : 1;
      qb = q1 * (1 + sq) / 2;
      dqbdve = q1 * (qb * this.ivar + this.iikf * gbe / sq); dqbdvc = q1 * (qb * this.ivaf + this.iikr * gbc / sq);
    }
    const cc = (cbe - cbc) / qb - cbc / p.br - cbcn, cb = cbe / p.bf + cben + cbc / p.br + cbcn;
    const gpi = gbe / p.bf + gben, gmu = gbc / p.br + gbcn;
    const go = (gbc + (cbe - cbc) * dqbdvc / qb) / qb, gm = (gbe - (cbe - cbc) * dqbdve / qb) / qb - go;
    // charges: transit (TF on the forward current over qb, TR on the reverse) and depletion
    let qde = 0, cde = 0;
    if (p.tf > 0) { if (vbe > 0) { qde = p.tf * cbe / qb; cde = p.tf * (gbe - cbe / qb * dqbdve) / qb; } else { qde = p.tf * cbe; cde = p.tf * gbe; } }
    const [qje, cje] = depletion(vbe, p.cje, p.vje, p.mje, p.fc), [qjc, cjc] = depletion(vbc, p.cjc, p.vjc, p.mjc, p.fc);
    return { cc, cb, gpi, gmu, gm, go, qbe: qde + qje, capbe: cde + cje, qbc: p.tr * cbc + qjc, capbc: p.tr * gbc + cjc };
  }
  hasQ() { return this.p.cje > 0 || this.p.cjc > 0 || this.p.tf > 0 || this.p.tr > 0; }
  stampA(c: Ctx) {
    const [ci, bi, ei] = this.nodes();
    if (this.p.rc > 0) stG(c, this.n[0], ci, 1 / this.p.rc);
    if (this.pb) { stG(c, this.n[1], bi, this.g1); if (this.g2 > 0) stG(c, bi, this.n[2], this.g2); }
    else if (this.p.rb > 0) stG(c, this.n[1], bi, 1 / this.p.rb);
    if (this.p.re > 0) stG(c, this.n[2], ei, 1 / this.p.re);
  }
  stampNL(c: Ctx) {
    const [nc, nb, ne] = this.nodes(), P = this.pol;
    const vbe = this.be.vd, vbc = this.bc.vd;
    const o = this.op(vbe, vbc);
    const S = c.S, A = c.A;
    const add = (r: number, col: number, v: number) => { if (r > 0 && col > 0) { const i = (r - 1) * S + col - 1; A[i] += v; gw(A, i); } };
    // current into the part at `node` = sign P (I0 + dvbe (vbe - vbe0) + dvbc (vbc - vbc0)), vbe = P (Vb - Ve), vbc = P (Vb - Vc)
    const stampCur = (node: number, sign: number, I0: number, dvbe: number, dvbc: number) => {
      const ieq = I0 - dvbe * vbe - dvbc * vbc;
      add(node, nb, sign * (dvbe + dvbc));
      add(node, ne, sign * -dvbe);
      add(node, nc, sign * -dvbc);
      if (node > 0) c.z[node - 1] -= sign * P * ieq;
    };
    // charges: the integrated current k (q(v) - q_prev) + history, linearised at the junction voltage
    let ibe0 = 0, gbeq = 0, ibc0 = 0, gbcq = 0;
    if (this.hasQ()) {
      const k = this.cbe.k(c);
      ibe0 = k * o.qbe + this.cbe.hist(c, this.qprev[0]); gbeq = k * o.capbe;
      ibc0 = k * o.qbc + this.cbc.hist(c, this.qprev[1]); gbcq = k * o.capbc;
    }
    // collector: cc minus the b-c charge current; base: cb plus both charge currents; emitter: the rest
    stampCur(nc, 1, o.cc - ibc0, o.gm + o.go, -o.go - o.gmu - gbcq);
    stampCur(nb, 1, o.cb + ibe0 + ibc0, o.gpi + gbeq, o.gmu + gbcq);
    stampCur(ne, -1, o.cc + o.cb + ibe0, o.gm + o.go + o.gpi + gbeq, -o.go);
    // bjt.rs load: what BJTconvTest reads (the charge currents in cc and cb, ag0 times the capacitances in gpi and gmu)
    this.lcc = o.cc - ibc0; this.lcb = o.cb + ibe0 + ibc0; this.lgpi = o.gpi + gbeq; this.lgmu = o.gmu + gbcq; this.lgm = o.gm; this.lgo = o.go;
  }
  lcc = 0; lcb = 0; lgpi = 0; lgmu = 0; lgm = 0; lgo = 0;
  /** bjt.rs temp_update tvcrit: vt ln(vt / (sqrt 2 IS)), with the thermal voltage itself (not N vt) */
  vcritB = 0.6;
  rust = true;
  /** bjt.rs load: vbe and vbc at the solution, each limited by pnjlim with vt and tvcrit against the last load's */
  limitLoad(c: Ctx, pred: boolean) {
    const [nc, nb, ne] = this.nodes(), P = this.pol;
    const vbe = P * (nv(c, nb) - nv(c, ne)), vbc = P * (nv(c, nb) - nv(c, nc));
    if (pred) { this.be.vd = vbe; this.bc.vd = vbc; }
    const [v1, l1] = pnjlimL(vbe, this.be.vd, VT, this.vcritB), [v2, l2] = pnjlimL(vbc, this.bc.vd, VT, this.vcritB);
    this.be.vd = v1; this.bc.vd = v2;
    return l1 || l2;
  }
  /** ngspice BJTconvTest (bjt.rs converged): the collector and base currents predicted at the solution */
  converged(c: Ctx) {
    const [nc, nb, ne] = this.nodes(), P = this.pol;
    const dvbe = P * (nv(c, nb) - nv(c, ne)) - this.be.vd, dvbc = P * (nv(c, nb) - nv(c, nc)) - this.bc.vd;
    const cchat = this.lcc + (this.lgm + this.lgo) * dvbe - (this.lgo + this.lgmu) * dvbc;
    const cbhat = this.lcb + this.lgpi * dvbe + this.lgmu * dvbc;
    const { reltol: rt, abstol: at } = CONV;
    if (Math.abs(cchat - this.lcc) > rt * Math.max(Math.abs(cchat), Math.abs(this.lcc)) + at) return false;
    return Math.abs(cbhat - this.lcb) <= rt * Math.max(Math.abs(cbhat), Math.abs(this.lcb)) + at;
  }
  accept(c: Ctx) {
    const [nc, nb, ne] = this.nodes(), P = this.pol;
    const vbe = P * (nv(c, nb) - nv(c, ne)), vbc = P * (nv(c, nb) - nv(c, nc));
    const o = this.op(vbe, vbc);
    let ibe = 0, ibc = 0;
    if (this.hasQ()) {
      this.cbe.accept(c, o.qbe, this.qprev[0], vbe); this.cbc.accept(c, o.qbc, this.qprev[1], vbc);
      this.qprev = [o.qbe, o.qbc]; ibe = this.cbe.i; ibc = this.cbc.i;
    }
    // pin currents into the part (the series resistances carry the same currents)
    this.pinI = [P * (o.cc - ibc), P * (o.cb + ibe + ibc), -P * (o.cc + o.cb + ibe)];
    // prebias: the base pin carries R1's current, the emitter pin also R2's (bjt.rs PreBias pin_currents)
    if (this.pb) { const vbi = nv(c, nb), i2 = this.g2 * (vbi - nv(c, this.n[2])); this.pinI[1] = this.g1 * (nv(c, this.n[1]) - vbi); this.pinI[2] -= i2; }
  }
  lte(c: Ctx, out: LteRec) {
    if (!this.hasQ()) return;
    const [nc, nb, ne] = this.nodes(), P = this.pol;
    const o = this.op(P * (nv(c, nb) - nv(c, ne)), P * (nv(c, nb) - nv(c, nc)));
    this.cbe.rec(c, out, o.qbe, this.qprev[0]); this.cbc.rec(c, out, o.qbc, this.qprev[1]);
  }
  save() { return [this.be.vd, this.bc.vd, this.cbe.v, this.cbe.i, this.cbc.v, this.cbc.i, this.qprev[0], this.qprev[1]]; }
  restore(s: any) {
    if (!Array.isArray(s)) return;
    this.be.vd = s[0]; this.bc.vd = s[1];
    if (s.length >= 6) [this.cbe.v, this.cbe.i, this.cbc.v, this.cbc.i] = s.slice(2, 6);
    if (s.length >= 8) this.qprev = [s[6], s[7]];
    else { const o = this.op(this.be.vd, this.bc.vd); this.qprev = [o.qbe, o.qbc]; }
  }
}

/** ngspice DEVfetlim / DEVlimvds (bs-engine num.rs fetlim, limvds; BSD-3). */
export function fetlim(vnew: number, vold: number, vto: number): number {
  const vtsthi = Math.abs(2 * (vold - vto)) + 2, vtstlo = 0.5 * vtsthi + 2, vtox = vto + 3.5, delv = vnew - vold;
  let v = vnew;
  if (vold >= vto) {
    if (vold >= vtox) {
      if (delv <= 0) { if (vnew >= vtox) { if (-delv > vtstlo) v = vold - vtstlo; } else v = Math.max(vnew, vto + 2); }
      else if (delv >= vtsthi) v = vold + vtsthi;
    } else if (delv <= 0) v = Math.max(vnew, vto - 0.5);
    else v = Math.min(vnew, vto + 4);
  } else if (delv <= 0) { if (-delv > vtsthi) v = vold - vtsthi; }
  else { const vtemp = vto + 0.5; if (vnew <= vtemp) { if (delv > vtstlo) v = vold + vtstlo; } else v = vtemp; }
  return v;
}
export function limvds(vnew: number, vold: number): number {
  if (vold >= 3.5) { if (vnew > vold) return Math.min(vnew, 3 * vold + 2); if (vnew < 3.5) return Math.max(vnew, 2); return vnew; }
  return vnew > vold ? Math.min(vnew, 4) : Math.max(vnew, -0.5);
}
/* ------------------------------------------------------------ MOSFET (semi/mos.rs level 1, ngspice mos1) */
const M_CHARGE = 1.6021766208e-19, M_BOLTZ = 1.38064852e-23, M_KOQ = M_BOLTZ / M_CHARGE, M_CTOK = 273.15, M_REFTEMP = 27 + M_CTOK;
const M_EPSOX = 3.9 * 8.854214871e-12, M_EPSSIL = 11.7 * 8.854214871e-12;
/** semi.rs Pr: the part's numeric parameters by lower-case ngspice name ("given" = present), with the datasheet figures
 *  (datasheet.rs mosfet: Rds(on) sets KP or RD, a second Rds(on) VTO) solved in */
function mosPr(part: BscPart): Map<string, number> {
  const m = new Map<string, number>();
  for (const [k0, v] of Object.entries(part.p ?? {})) {
    if (v === null || v === undefined || (typeof v === 'string' && !v.trim())) continue;
    const x = typeof v === 'number' ? v : typeof v === 'boolean' ? (v ? 1 : 0) : typeof v === 'string' ? Number(v) : NaN;
    if (!Number.isFinite(x)) continue;
    const k = k0.toLowerCase();
    if (!m.has(k)) m.set(k, x);
  }
  const g = (ks: string[]) => { for (const k of ks) if (m.has(k)) return m.get(k)!; return undefined; };
  const r1 = g(['rdson']);
  if (r1 !== undefined && r1 > 0) {
    const rd = g(['rd']) ?? 0, rs = g(['rs']) ?? 0, pmos = part.type === 'pmos';
    const v1 = Math.abs(g(['vgs_rds']) ?? 10), v2 = Math.abs(g(['vgs_rds2']) ?? 4.5);
    const c1 = Math.max(r1 - rd - rs, 1e-9), r2 = g(['rdson2']), c2 = r2 !== undefined ? Math.max(r2 - rd - rs, 1e-9) : undefined;
    let vto = g(['vto', 'vt0', 'vth0']);
    if (vto !== undefined) vto = Math.abs(vto);
    else if (c2 !== undefined && c2 > c1 && v1 > v2) {
      const v = (c1 * v1 - c2 * v2) / (c1 - c2);
      if (v > 0 && v < v2) { vto = v; m.set('vto', pmos ? -v : v); }
    }
    const vgst = v1 - (vto ?? 2);
    if (vgst > 0) {
      const mult = g(['mult', 'm']) ?? 1, theta = (g(['level']) ?? 1) === 3 ? g(['theta']) ?? 0 : 0, wl = (g(['w']) ?? 1e-4) / (g(['l']) ?? 1e-4);
      const kp0 = g(['kp']);
      let done = false;
      if (kp0 !== undefined && kp0 > 0) {
        const rdNew = r1 - rs - (1 + theta * vgst) / (kp0 * vgst * mult * wl);
        if (rdNew >= 0 && Number.isFinite(rdNew)) { m.set('rd', rdNew); done = true; }
      }
      if (!done) { const kp = (1 + theta * vgst) / (c1 * vgst * mult * wl); if (Number.isFinite(kp) && kp > 0) m.set('kp', kp); }
    }
  }
  return m;
}
/** One integration state as engine.rs States keeps it: q0 and its derivative c0 recorded by the present load
 *  (LoadCtx::integrate), q1 and c1 of the last accepted point, q2 one before (Gear-2) */
export class QSt {
  q0 = 0; c0 = 0; q1 = 0; c1 = 0; q2 = 0;
  /** LoadCtx::integrate: records q, returns dq/dt (0 at the DC point) */
  integ(c: Ctx, q: number): number {
    this.q0 = q;
    if (c.dc) { this.c0 = 0; return 0; }
    const cq = c.gear ? c.gear[0] * q + c.gear[1] * this.q1 + c.gear[2] * this.q2 : ag0(c) * (q - this.q1) - (c.trap ? this.c1 : 0);
    this.c0 = cq;
    return cq;
  }
  /** States::rotate at an accepted point */
  accept() { this.q2 = this.q1; this.q1 = this.q0; this.c1 = this.c0; }
}
/** The (row, column) terminals of every matrix entry ngspice's MOS load touches, terminals d g s b d' s' as 0 to 5 (mos.rs
 *  STAMPS) */
const MOS_STAMPS: [number, number][] = [[0, 0], [1, 1], [2, 2], [3, 3], [4, 4], [5, 5], [0, 4], [1, 3], [1, 4], [1, 5], [2, 5], [3, 1], [3, 4], [3, 5], [4, 0], [4, 1], [4, 3], [4, 5], [5, 1], [5, 2], [5, 3], [5, 4]];
/** The MOSFET as bs-engine devices/semi/mos.rs, level 1 (Shichman-Hodges) from ngspice mos1 (MOS1temp, MOS1load,
 *  MOS1convTest, DEVqmeyer; BSD-3): VTO, KP, GAMMA, PHI, LAMBDA, RD / RS or RSH NRD / NRS (internal drain' and source'),
 *  IS / JS AD / AS bulk junctions with gmin, CBD / CBS or CJ AD / AS + CJSW PD / PS depletion charges with MJ, MJSW, PB,
 *  FC, Meyer gate capacitances with TOX and CGSO / CGDO / CGBO, NSUB / NSS / TPG, UO, LD, L, W, M, TNOM and TEMP / DTEMP;
 *  the BetterSPICE extras cgs / cgd (fixed capacitors between the pins) and the body diode (IS 1 pA, N 1) of the power
 *  variants; the legacy defaults VTO 2 V, KP 0.1, LAMBDA 0.01, Rds(on) from the datasheet figures. ngspice's limiting
 *  (DEVfetlim on vgs or vgd, DEVlimvds, pnjlim on the bulk junction) in the load, MOS1convTest on the drain and bulk
 *  currents in Newton. Levels 2 (Grove-Frohman, mos2load.c) and 3 (semi-empirical, mos3load.c) as mos.rs ids2 / ids3 with
 *  their temperature update (beta J1; they ran on the level 1 equations before). The model before F17 had the channel, a
 *  body diode and the gate capacitors only: no bulk junctions, no RD from Rds(on), a voltage test of its own in Newton. */
class Mos extends Dev {
  spec: ParamSpec = { vto: { def: 2 }, kp: { def: 0.1, gt: 0 }, lambda: { def: 0.01, min: 0 }, bodyDiode: { def: 0 }, cgs: { def: 0 }, cgd: { def: 0 }, rds_on: { def: undefined } };
  nl = true; iter = true; rust = true;
  ty = 1;
  /** the model (mos.rs MosModel, NaN = not given) and its temperature-adjusted values (MosT) */
  md: Record<string, number> = {};
  T: Record<string, number> = {};
  /** d g s b d' s' as nodes of this engine (0 = ground) */
  n6 = [0, 0, 0, 0, 0, 0];
  // the last load (ngspice state0)
  vgs = 0; vds = 0; vbs = 0; von = 0; cd = 0; gm = 0; gds = 0; gmbs = 0; gbd = 0; gbs = 0; cbd = 0; cbs = 0; mode = 1;
  cap = [0, 0, 0];
  // the last accepted point (ngspice state1) for the Meyer charges
  vgs1 = 0; vds1 = 0; vbs1 = 0; cap1 = [0, 0, 0];
  /** qgs qgd qgb qbd qbs */
  qs = [new QSt(), new QSt(), new QSt(), new QSt(), new QSt()];
  hasQ = false;
  sv = new Float64Array(22);
  rhs = new Float64Array(6);
  body: Diode | null = null;
  ccgs = new JCapState(); ccgd = new JCapState();
  cgsX = 0; cgdX = 0;
  /** the VDMOS gate-drain curve in place of cgd (cgdmin, cgdmax, a), and the gate resistance */
  curve: { cmin: number; cmax: number; a: number } | null = null;
  rg = 0;
  /** the node of the channel's gate: behind rg when there is one */
  gi() { return this.rg > 0 ? this.internal[this.nInternal - 1] : this.n[1]; }
  /** charge of the gate-drain curve at v = V(g) - V(d) (vdmos.rs CgdCurve) */
  qgd(v: number) { const k = this.curve!, t = this.ty; return t * cgdCharge(t * v, 0, k.cmin, k.cmax, k.a); }
  /** its charge at the last accepted point, worked out once per point: every iteration of a step needs it */
  qgdLast() { if (this.ccgd.v !== this.lastV) { this.lastV = this.ccgd.v; this.lastQ = this.qgd(this.lastV); } return this.lastQ; }
  private lastV = NaN; private lastQ = 0;
  private started = false;
  setup() {
    const part = this.part, pmos = part.type === 'pmos';
    this.ty = pmos ? -1 : 1;
    const pr = mosPr(part);
    const g = (ks: string[]) => { for (const k of ks) if (pr.has(k)) return pr.get(k)!; return undefined; };
    const or = (ks: string[], d: number) => g(ks) ?? d;
    let vto = g(['vto', 'vt0']), kp = g(['kp']), lambda = g(['lambda']);
    const tox0 = g(['tox']), tox = tox0 !== undefined && tox0 !== 0 ? tox0 : undefined, nsub = g(['nsub']);
    // mos.rs from_part: LEVEL 2 or 3 picks that level, anything else level 1
    const lv = Math.trunc(or(['level'], 1)), level = lv === 2 || lv === 3 ? lv : 1;
    if (level === 1) {
      // the legacy part defaults (a plain schematic MOSFET without a model card)
      if (vto === undefined && nsub === undefined) vto = pmos ? -2 : 2;
      if (kp === undefined && tox === undefined) {
        const sp = part.p ?? {}, raw = sp.rds_on, has = raw !== undefined && raw !== null && !(typeof raw === 'string' && !raw.trim());
        const r = Number(raw);
        kp = has ? 1 / (Math.max(Number.isFinite(r) ? r : 0.1, 1e-6) * Math.max(10 - Math.abs(vto ?? 0), 1)) : 0.1;
      }
      if (lambda === undefined) lambda = 0.01;
    }
    if (lambda === undefined) lambda = 0;
    if (part.variant === 'dep' && vto !== undefined) vto = pmos ? Math.abs(vto) : -Math.abs(vto);
    const power = part.variant === 'power' || part.variant === 'gan' || part.variant === 'sic';
    const tn = g(['tnom', 'tref']), tp = g(['temp']);
    this.md = {
      vto: vto ?? NaN, vtoG: vto !== undefined ? 1 : 0, kp: kp ?? NaN, kpG: kp !== undefined ? 1 : 0, lambda,
      gamma: g(['gamma']) ?? NaN, phi: g(['phi']) ?? NaN, rd: g(['rd']) ?? NaN, rs: g(['rs']) ?? NaN, rsh: g(['rsh']) ?? NaN,
      rdw: g(['rdw']) ?? NaN, rsw: g(['rsw']) ?? NaN,
      cbd: g(['cbd']) ?? NaN, cbs: g(['cbs']) ?? NaN, is: or(['is'], 1e-14), pb: or(['pb'], 0.8), cgso: or(['cgso'], 0), cgdo: or(['cgdo'], 0), cgbo: or(['cgbo'], 0),
      cj: g(['cj']) ?? NaN, mj: or(['mj'], 0.5), cjsw: g(['cjsw']) ?? NaN, mjsw: or(['mjsw'], level === 1 ? 0.5 : 0.33), js: or(['js'], 0), tox: tox ?? NaN, ld: or(['ld'], 0),
      level, delta: or(['delta'], 0), uexp: or(['uexp'], 0), ucrit: or(['ucrit'], 1e4), vmax: or(['vmax'], 0), xj: or(['xj'], 0), neff: or(['neff'], 1), nfs: or(['nfs'], 0),
      theta: or(['theta'], 0), eta: or(['eta'], 0), kappa: or(['kappa'], 0.2), xl: or(['xl'], 0), wd: or(['wd'], 0), xw: or(['xw'], 0), delvto: or(['delvto', 'delvt0'], 0),
      uo: g(['uo', 'u0']) ?? NaN, fc: or(['fc'], 0.5), nsub: nsub ?? NaN, tpg: g(['tpg']) ?? NaN, nss: g(['nss']) ?? NaN,
      l: or(['l'], 1e-4), w: or(['w'], 1e-4), ad: or(['ad'], 0), as: or(['as'], 0), pd: or(['pd'], 0), ps: or(['ps'], 0), nrd: or(['nrd'], 1), nrs: or(['nrs'], 1),
      mult: or(['mult', 'm'], 1), tnom: tn !== undefined ? tn + M_CTOK : NaN, temp: tp !== undefined ? tp + M_CTOK : NaN, dtemp: or(['dtemp'], 0),
    };
    const num = (k: string) => { const raw = (part.p ?? {})[k], v = typeof raw === 'boolean' ? (raw ? 1 : 0) : Number(raw); return Number.isFinite(v) ? v : 0; };
    const cmax = num('cgdmax'), numOr = (k: string, d: number) => ((part.p ?? {})[k] ?? null) === null ? d : num(k);
    this.curve = cmax > 0 ? { cmin: num('cgdmin'), cmax, a: numOr('a', 1) } : null;
    this.lastV = NaN;
    this.cgsX = num('cgs'); this.cgdX = this.curve ? 0 : num('cgd'); this.rg = Math.max(num('rg'), 0);
    const bodyRaw = (part.p ?? {}).bodyDiode;
    const body = (bodyRaw === undefined || bodyRaw === null ? (power ? 1 : 0) : num('bodyDiode')) !== 0;
    this.level = level;
    this.T = this.temp();
    this.nInternal = (this.T.gdr !== 0 ? 1 : 0) + (this.T.gsr !== 0 ? 1 : 0) + (this.rg > 0 ? 1 : 0);
    if (body) {
      if (!this.body) { this.body = new Diode({ id: part.id, type: 'diode', pins: [], p: { is: 1e-12, n: 1 } } as unknown as BscPart, [0, 0]); this.body.init(); }
    } else this.body = null;
    const T = this.T;
    this.hasQ = T.oxcap !== 0 || T.cgs_ov !== 0 || T.cgd_ov !== 0 || T.cgb_ov !== 0 || T.czbd !== 0 || T.czbdsw !== 0 || T.czbs !== 0 || T.czbssw !== 0;
    // mos.rs Mos::new: von starts at the threshold
    if (!this.started) { this.von = this.ty * T.tvto; this.started = true; }
  }
  /** mos.rs temp_update (ngspice mos1temp.c, mos2temp.c, mos3temp.c) */
  temp(): Record<string, number> {
    const md = this.md, ty = this.ty, lvl = md.level;
    const tnom = Number.isFinite(md.tnom) ? md.tnom : M_REFTEMP;
    const temp = Number.isFinite(md.temp) ? md.temp : M_REFTEMP + md.dtemp;
    const fact1 = tnom / M_REFTEMP, vtnom = tnom * M_KOQ, kt1 = M_BOLTZ * tnom;
    const egfet1 = 1.16 - (7.02e-4 * tnom * tnom) / (tnom + 1108);
    const arg1 = -egfet1 / (kt1 + kt1) + 1.1150877 / (M_BOLTZ * (M_REFTEMP + M_REFTEMP));
    const pbfact1 = -2 * vtnom * (1.5 * Math.log(fact1) + M_CHARGE * arg1);
    let phi = Number.isFinite(md.phi) ? md.phi : 0.6, gamma = Number.isFinite(md.gamma) ? md.gamma : 0, vt0 = md.vtoG ? md.vto : 0;
    // levels 2 and 3: TOX 1e-7 by default
    const toxL = lvl === 1 ? md.tox : Number.isFinite(md.tox) ? md.tox : 1e-7;
    const cox = Number.isFinite(toxL) ? M_EPSOX / toxL : 0;
    const uo = Number.isFinite(md.uo) ? md.uo : 600;
    let kp = md.kpG ? md.kp : 2e-5;
    let xd = 0, alpha = 0, coeffDep = 0;
    if (cox !== 0) {
      if (!md.kpG) kp = uo * cox * 1e-4;
      if (Number.isFinite(md.nsub)) {
        const nsub = md.nsub;
        const ni = lvl === 3 ? 1.45e16 * ((tnom / 300) * Math.sqrt(tnom / 300) * Math.exp(0.5 * egfet1 * ((1 / 300) - (1 / tnom)) / M_KOQ)) : 1.45e16;
        if (nsub * 1e6 > ni) {
          if (!Number.isFinite(md.phi)) phi = Math.max(2 * vtnom * Math.log(nsub * 1e6 / ni), 0.1);
          const fermis = ty * 0.5 * phi;
          let wkfng = 3.2;
          const tpg = Number.isFinite(md.tpg) ? md.tpg : 1;
          if (tpg !== 0) { const fermig = ty * tpg * 0.5 * egfet1; wkfng = 3.25 + 0.5 * egfet1 - fermig; }
          const wkfngs = wkfng - (3.25 + 0.5 * egfet1 + fermis);
          if (!Number.isFinite(md.gamma)) {
            gamma = Math.sqrt(2 * 11.70 * 8.854214871e-12 * M_CHARGE * nsub * 1e6) / cox;
            if (lvl === 3) gamma = Math.sqrt(2 * M_EPSSIL * M_CHARGE * nsub * 1e6) / cox;
          }
          if (!md.vtoG) { const nss = Number.isFinite(md.nss) ? md.nss : 0, vfb = wkfngs - nss * 1e4 * M_CHARGE / cox; vt0 = vfb + ty * (gamma * Math.sqrt(phi) + phi); }
          if (lvl === 2) xd = Math.sqrt((M_EPSSIL + M_EPSSIL) / (M_CHARGE * nsub * 1e6));
          if (lvl === 3) { alpha = (M_EPSSIL + M_EPSSIL) / (M_CHARGE * nsub * 1e6); coeffDep = Math.sqrt(alpha); }
        }
      }
    }
    const cjG = Number.isFinite(md.cj), cjswG = Number.isFinite(md.cjsw), cbdG = Number.isFinite(md.cbd), cbsG = Number.isFinite(md.cbs);
    const vt = temp * M_KOQ, ratio = temp / tnom, fact2 = temp / M_REFTEMP, kt = temp * M_BOLTZ;
    const egfet = 1.16 - (7.02e-4 * temp * temp) / (temp + 1108);
    const arg = -egfet / (kt + kt) + 1.1150877 / (M_BOLTZ * (M_REFTEMP + M_REFTEMP));
    const pbfact = -2 * vt * (1.5 * Math.log(fact2) + M_CHARGE * arg);
    const ratio4 = ratio * Math.sqrt(ratio), tkp = kp / ratio4, tuo = uo / ratio4;
    const narrow3 = md.delta * 0.5 * Math.PI * M_EPSSIL / cox;
    const phio = (phi - pbfact1) / fact1, tphi = fact2 * phio + pbfact;
    const delv = lvl === 3 ? md.delvto : 0;
    const tvbi = delv + vt0 - ty * (gamma * Math.sqrt(phi)) + 0.5 * (egfet1 - egfet) + ty * 0.5 * (tphi - phi);
    const tvto = tvbi + ty * gamma * Math.sqrt(tphi);
    const tsat = md.is * Math.exp(-egfet / vt + egfet1 / vtnom), tsatd = md.js * Math.exp(-egfet / vt + egfet1 / vtnom);
    const pbo = (md.pb - pbfact1) / fact1, gmaold = (md.pb - pbo) / pbo;
    let capfact = 1 / (1 + md.mj * (4e-4 * (tnom - M_REFTEMP) - gmaold));
    let tcbd = (cbdG ? md.cbd : 0) * capfact, tcbs = (cbsG ? md.cbs : 0) * capfact, tcj = (cjG ? md.cj : 0) * capfact;
    capfact = 1 / (1 + md.mjsw * (4e-4 * (tnom - M_REFTEMP) - gmaold));
    let tcjsw = (cjswG ? md.cjsw : 0) * capfact;
    const tbulkpot = fact2 * pbo + pbfact, gmanew = (tbulkpot - pbo) / pbo;
    capfact = 1 + md.mj * (4e-4 * (temp - M_REFTEMP) - gmanew);
    tcbd *= capfact; tcbs *= capfact; tcj *= capfact;
    tcjsw *= 1 + md.mjsw * (4e-4 * (temp - M_REFTEMP) - gmanew);
    const tdepcap = md.fc * tbulkpot, m = md.mult;
    const useDens = lvl === 3 ? md.js !== 0 : tsatd !== 0, dens = useDens && md.ad !== 0 && md.as !== 0;
    let vcrit_d: number, vcrit_s: number;
    if (!dens) { const v = vt * Math.log(vt / (Math.SQRT2 * m * tsat)); vcrit_d = v; vcrit_s = v; }
    else { vcrit_d = vt * Math.log(vt / (Math.SQRT2 * m * tsatd * md.ad)); vcrit_s = vt * Math.log(vt / (Math.SQRT2 * m * tsatd * md.as)); }
    const jcap = (cbG: boolean, tcb: number, area: number, perim: number): [number, number] => [cbG ? tcb * m : cjG ? tcj * area * m : 0, cjswG ? tcjsw * perim * m : 0];
    const [czbd, czbdsw] = jcap(cbdG, tcbd, md.ad, md.pd), [czbs, czbssw] = jcap(cbsG, tcbs, md.as, md.ps);
    const a = 1 - md.fc, sarg = Math.exp(-md.mj * Math.log(a)), sargsw = Math.exp(-md.mjsw * Math.log(a));
    const fs = (cz: number, czsw: number): [number, number, number] => {
      const f2 = cz * (1 - md.fc * (1 + md.mj)) * sarg / a + czsw * (1 - md.fc * (1 + md.mjsw)) * sargsw / a;
      const f3 = cz * md.mj * sarg / a / tbulkpot + czsw * md.mjsw * sargsw / a / tbulkpot;
      const f4 = cz * tbulkpot * (1 - a * sarg) / (1 - md.mj) + czsw * tbulkpot * (1 - a * sargsw) / (1 - md.mjsw) - f3 / 2 * (tdepcap * tdepcap) - tdepcap * f2;
      return [f2, f3, f4];
    };
    const [f2d, f3d, f4d] = fs(czbd, czbdsw), [f2s, f3s, f4s] = fs(czbs, czbssw);
    // rdw/rsw are series resistances per width (ohm x metre): RD = rdw / W at the width the part runs at; an explicit
    // rd/rs wins (mos.rs)
    const series = (r: number, rw: number) => Number.isFinite(r) ? r : (Number.isFinite(rw) && md.w > 0 ? rw / md.w : NaN);
    const cond = (r: number, sq: number) => Number.isFinite(r) ? (r !== 0 ? m / r : 0) : (Number.isFinite(md.rsh) && md.rsh !== 0 && sq !== 0 ? m / (md.rsh * sq) : 0);
    const leff = lvl === 3 ? md.l - 2 * md.ld + md.xl : md.l - 2 * md.ld, weff = lvl === 3 ? md.w - 2 * md.wd + md.xw : md.w;
    const dsat = dens ? tsatd * m * md.ad : m * tsat, ssat = dens ? tsatd * m * md.as : m * tsat;
    return {
      vt, tphi, tvbi, tvto, tbulkpot, tdepcap, gamma, dsat, ssat, vcrit_d, vcrit_s, czbd, czbdsw, czbs, czbssw, f2d, f3d, f4d, f2s, f3s, f4s,
      gdr: cond(series(md.rd, md.rdw), md.nrd), gsr: cond(series(md.rs, md.rsw), md.nrs), beta: tkp * m * weff / leff, oxcap: cox * leff * m * weff,
      leff, weff, cox, tuo, xd, alpha, coeffDep, narrow3,
      cgs_ov: md.cgso * m * weff, cgd_ov: md.cgdo * m * weff, cgb_ov: md.cgbo * m * leff,
    };
  }
  /** the nodes d g s b d' s' (the internal d' and s' behind RD and RS, mos.rs setup) */
  nodes6(): number[] {
    const n = this.n, n6 = this.n6;
    let k = 0;
    n6[0] = n[0]; n6[1] = this.gi(); n6[2] = n[2]; n6[3] = n.length >= 4 ? n[3] : n[2];
    n6[4] = this.T.gdr !== 0 ? this.internal[k++] : n[0];
    n6[5] = this.T.gsr !== 0 ? this.internal[k++] : n[2];
    return n6;
  }
  /** (vgs, vds, vbs) in the n-type frame at the internal nodes (mos.rs volts) */
  volts(c: Ctx): [number, number, number] { this.voltsTo(c); return [this.uGs, this.uDs, this.uBs]; }
  /** volts() into uGs, uDs, uBs (the Newton loop's calls make no array) */
  uGs = 0; uDs = 0; uBs = 0;
  voltsTo(c: Ctx) {
    const n = this.nodes6(), t = this.ty, xs = nv(c, n[5]);
    this.uGs = t * (nv(c, n[1]) - xs); this.uDs = t * (nv(c, n[4]) - xs); this.uBs = t * (nv(c, n[3]) - xs);
  }
  /** the model level (a field: the level 1 drain current is on every Newton iteration's path) */
  level = 1;
  /** mos.rs ids: the drain current (cdrain, gm, gds, gmbs, von, vdsat), level 1 here (mos1load.c Shichman-Hodges), levels 2
   *  and 3 in mosIds2 / mosIds3 */
  ids(lvgs: number, lvds: number, lvbs: number): [number, number, number, number, number, number] {
    if (this.level !== 1) return this.level === 2 ? mosIds2(this.md, this.T, this.ty, lvgs, lvds, lvbs) : mosIds3(this.md, this.T, this.ty, lvgs, lvds, lvbs);
    const T = this.T;
    let sarg: number;
    if (lvbs <= 0) sarg = Math.sqrt(T.tphi - lvbs);
    else { const s = Math.sqrt(T.tphi); sarg = Math.max(s - lvbs / (s + s), 0); }
    const von = T.tvbi * this.ty + T.gamma * sarg, vgst = lvgs - von, vdsat = Math.max(vgst, 0);
    // gmbs = gm gamma (-d sarg / d vbs): 1 / (2 sarg) on the square-root branch, 1 / (2 sqrt(phi)) on the linearised one of
    // a forward-biased bulk (mos.rs ids1, OR1-4; ngspice's mos1load.c keeps 1 / (2 sarg) there)
    const arg = sarg <= 0 ? 0 : lvbs <= 0 ? T.gamma / (sarg + sarg) : T.gamma / (2 * Math.sqrt(T.tphi));
    if (vgst <= 0) return [0, 0, 0, 0, von, vdsat];
    const beta = T.beta, l = this.md.lambda, betap = beta * (1 + l * lvds);
    if (vgst <= lvds) { const gm = betap * vgst; return [betap * vgst * vgst * 0.5, gm, l * beta * vgst * vgst * 0.5, gm * arg, von, vdsat]; }
    const gm = betap * lvds;
    return [betap * lvds * (vgst - 0.5 * lvds), gm, betap * (vgst - lvds) + l * beta * lvds * (vgst - 0.5 * lvds), gm * arg, von, vdsat];
  }
  /** the body diode's nodes: anode the source, cathode the drain for an n-channel, the other way round for a p-channel */
  bodyNodes(b: Diode) { const n = this.n; b.n[0] = this.ty > 0 ? n[2] : n[0]; b.n[1] = this.ty > 0 ? n[0] : n[2]; }
  /** mos.rs load, its limiting: fetlim on vgs (vds >= 0) or vgd, limvds, pnjlim on the bulk junction (noncon) */
  limitLoad(c: Ctx, pred: boolean) {
    this.voltsTo(c);
    let vgs = this.uGs, vds = this.uDs, vbs = this.uBs;
    if (pred) { this.vgs = vgs; this.vds = vds; this.vbs = vbs; }
    let vgd = vgs - vds;
    const vgdo = this.vgs - this.vds, von = this.von * this.ty, T = this.T;
    if (this.vds >= 0) { vgs = fetlim(vgs, this.vgs, von); vds = vgs - vgd; vds = limvds(vds, this.vds); vgd = vgs - vds; }
    else { vgd = fetlim(vgd, vgdo, von); vds = vgs - vgd; vds = -limvds(-vds, -this.vds); vgs = vgd + vds; }
    let lim: boolean;
    if (vds >= 0) { const r = pnjlimL(vbs, this.vbs, T.vt, T.vcrit_s); vbs = r[0]; lim = r[1]; }
    else { const r = pnjlimL(vbs - vds, this.vbs - this.vds, T.vt, T.vcrit_d); vbs = r[0] + vds; lim = r[1]; }
    this.vgs = vgs; this.vds = vds; this.vbs = vbs;
    const b = this.body;
    if (b) { this.bodyNodes(b); if (b.limitLoad(c, pred)) lim = true; }
    return lim;
  }
  /** mos.rs junction: a bulk junction's current and conductance with gmin */
  static junction(v: number, isat: number, vt: number, gmin: number): [number, number] {
    if (v <= -3 * vt) return [gmin * v - isat, gmin];
    const e = expc(v / vt);
    return [isat * (e - 1) + gmin * v, isat * e / vt + gmin];
  }
  /** junction() into jI, jG */
  jI = 0; jG = 0;
  junctionTo(v: number, isat: number, vt: number, gmin: number) {
    if (v <= -3 * vt) { this.jI = gmin * v - isat; this.jG = gmin; return; }
    const e = expc(v / vt);
    this.jI = isat * (e - 1) + gmin * v; this.jG = isat * e / vt + gmin;
  }
  /** mos.rs bulk_charge */
  bulkQ(v: number, cz: number, czsw: number, f2: number, f3: number, f4: number): [number, number] {
    if (cz === 0 && czsw === 0) return [0, 0];
    const T = this.T, mj = this.md.mj, mjsw = this.md.mjsw;
    if (v < T.tdepcap) {
      const arg = 1 - v / T.tbulkpot;
      const sarg = mj === 0.5 ? 1 / Math.sqrt(arg) : Math.exp(-mj * Math.log(arg)), sargsw = mjsw === 0.5 ? 1 / Math.sqrt(arg) : Math.exp(-mjsw * Math.log(arg));
      return [T.tbulkpot * (cz * (1 - arg * sarg) / (1 - mj) + czsw * (1 - arg * sargsw) / (1 - mjsw)), cz * sarg + czsw * sargsw];
    }
    return [f4 + v * (f2 + v * (f3 / 2)), f2 + f3 * v];
  }
  /** mos.rs load: the equations at the point limitLoad left (vgs, vds, vbs), stamped as ngspice's 22 entries */
  stampNL(c: Ctx) {
    const ty = this.ty, T = this.T, vt = T.vt, gmin = 1e-12;
    const vgs = this.vgs, vds = this.vds, vbs = this.vbs;
    const vbd = vbs - vds, vgd = vgs - vds, vgb = vgs - vbs;
    this.junctionTo(vbs, T.ssat, vt, gmin);
    let cbs = this.jI, gbs = this.jG;
    this.junctionTo(vbd, T.dsat, vt, gmin);
    let cbd = this.jI, gbd = this.jG;
    const mode = vds >= 0 ? 1 : -1;
    const [cdrain, gm, gds, gmbs, von, vdsat] = mode > 0 ? this.ids(vgs, vds, vbs) : this.ids(vgd, -vds, vbd);
    let cd = mode * cdrain - cbd;
    let gcgs = 0, gcgd = 0, gcgb = 0, ceqgs = 0, ceqgd = 0, ceqgb = 0;
    if (this.hasQ) {
      // bulk junction charges and the Meyer gate charges (half from this point, half from the last accepted one)
      const [qbd, capbd] = this.bulkQ(vbd, T.czbd, T.czbdsw, T.f2d, T.f3d, T.f4d), [qbs, capbs] = this.bulkQ(vbs, T.czbs, T.czbssw, T.f2s, T.f3s, T.f4s);
      const dc = !!c.dc, a0 = dc ? 0 : ag0(c);
      const cqbd = this.qs[3].integ(c, qbd), cqbs = this.qs[4].integ(c, qbs);
      gbd += a0 * capbd; cbd += cqbd; cd -= cqbd; gbs += a0 * capbs; cbs += cqbs;
      const h = mode > 0 ? qmeyer(vgs, vgd, von, vdsat, T.tphi, T.oxcap) : qmeyer(vgd, vgs, von, vdsat, T.tphi, T.oxcap);
      const cgsH = mode > 0 ? h[0] : h[1], cgdH = mode > 0 ? h[1] : h[0], cgbH = h[2];
      this.cap[0] = cgsH; this.cap[1] = cgdH; this.cap[2] = cgbH;
      const caps = dc ? [2 * cgsH + T.cgs_ov, 2 * cgdH + T.cgd_ov, 2 * cgbH + T.cgb_ov] : [cgsH + this.cap1[0] + T.cgs_ov, cgdH + this.cap1[1] + T.cgd_ov, cgbH + this.cap1[2] + T.cgb_ov];
      const vgs1 = this.vgs1, vgd1 = vgs1 - this.vds1, vgb1 = vgs1 - this.vbs1;
      const vs = [vgs, vgd, vgb], vs1 = [vgs1, vgd1, vgb1], gc = [0, 0, 0], ceq = [0, 0, 0];
      for (let k = 0; k < 3; k++) {
        const q = dc ? vs[k] * caps[k] : (vs[k] - vs1[k]) * caps[k] + this.qs[k].q1;
        const cq = this.qs[k].integ(c, q);
        gc[k] = a0 * caps[k]; ceq[k] = cq - gc[k] * vs[k];
      }
      gcgs = gc[0]; gcgd = gc[1]; gcgb = gc[2]; ceqgs = ceq[0]; ceqgd = ceq[1]; ceqgb = ceq[2];
    }
    this.von = ty * von; this.mode = mode; this.cd = cd; this.gm = gm; this.gds = gds; this.gmbs = gmbs;
    this.gbd = gbd; this.gbs = gbs; this.cbd = cbd; this.cbs = cbs;
    const ceqbs = ty * (cbs - gbs * vbs), ceqbd = ty * (cbd - gbd * vbd);
    let xnrm: number, xrev: number, cdreq: number;
    if (mode >= 0) { xnrm = 1; xrev = 0; cdreq = ty * (cdrain - gds * vds - gm * vgs - gmbs * vbs); }
    else { xnrm = 0; xrev = 1; cdreq = -ty * (cdrain - gds * (-vds) - gm * vgd - gmbs * vbd); }
    const rhs = this.rhs;
    rhs[0] = 0; rhs[2] = 0;
    rhs[1] = -(ty * (ceqgs + ceqgb + ceqgd));
    rhs[3] = -(ceqbs + ceqbd - ty * ceqgb);
    rhs[4] = ceqbd - cdreq + ty * ceqgd;
    rhs[5] = cdreq + ceqbs + ty * ceqgs;
    const gdr = T.gdr, gsr = T.gsr, sv = this.sv;
    sv[0] = gdr; sv[1] = gcgd + gcgs + gcgb; sv[2] = gsr; sv[3] = gbd + gbs + gcgb;
    sv[4] = gdr + gds + gbd + xrev * (gm + gmbs) + gcgd; sv[5] = gsr + gds + gbs + xnrm * (gm + gmbs) + gcgs;
    sv[6] = -gdr; sv[7] = -gcgb; sv[8] = -gcgd; sv[9] = -gcgs; sv[10] = -gsr; sv[11] = -gcgb; sv[12] = -gbd; sv[13] = -gbs; sv[14] = -gdr;
    sv[15] = (xnrm - xrev) * gm - gcgd; sv[16] = -gbd + (xnrm - xrev) * gmbs; sv[17] = -gds - xnrm * (gm + gmbs);
    sv[18] = -(xnrm - xrev) * gm - gcgs; sv[19] = -gsr; sv[20] = -gbs - (xnrm - xrev) * gmbs; sv[21] = -gds - xrev * (gm + gmbs);
    const n = this.nodes6(), S = c.S, A = c.A;
    for (let k = 0; k < 22; k++) {
      const r0 = n[MOS_STAMPS[k][0]], c0 = n[MOS_STAMPS[k][1]];
      if (r0 > 0 && c0 > 0) { const i = (r0 - 1) * S + c0 - 1; A[i] += sv[k]; gw(A, i); }
    }
    for (let k = 0; k < 6; k++) if (n[k] > 0) c.z[n[k] - 1] += rhs[k];
    const b = this.body;
    if (b) { this.bodyNodes(b); b.stampNL(c); }
    if (this.curve) {
      const k = this.curve, g = this.gi(), d = this.n[0], v = nv(c, g) - nv(c, d);
      const [q, cap] = chargeAndCap(ty * v, k.cmin, k.cmax, k.a), G = this.ccgd.k(c) * cap;
      stG(c, g, d, G);
      stI(c, g, d, this.ccgd.k(c) * (ty * q) + this.ccgd.hist(c, this.qgdLast()) - G * v);
    }
  }
  /** ngspice MOS1convTest (mos.rs converged): the drain and bulk currents predicted at the solution, then the body diode */
  converged(c: Ctx) {
    this.voltsTo(c);
    const vgs = this.uGs, vds = this.uDs, vbs = this.uBs;
    const vbd = vbs - vds, vgd = vgs - vds, vgdo = this.vgs - this.vds;
    const delvbs = vbs - this.vbs, delvbd = vbd - (this.vbs - this.vds), delvgs = vgs - this.vgs, delvds = vds - this.vds, delvgd = vgd - vgdo;
    const cdhat = this.mode >= 0 ? this.cd - this.gbd * delvbd + this.gmbs * delvbs + this.gm * delvgs + this.gds * delvds
      : this.cd - (this.gbd - this.gmbs) * delvbd - this.gm * delvgd + this.gds * delvds;
    const cbhat = this.cbs + this.cbd + this.gbd * delvbd + this.gbs * delvbs;
    const rt = CONV.reltol, at = CONV.abstol;
    if (Math.abs(cdhat - this.cd) >= rt * Math.max(Math.abs(cdhat), Math.abs(this.cd)) + at) return false;
    const cb = this.cbs + this.cbd;
    if (Math.abs(cbhat - cb) > rt * Math.max(Math.abs(cbhat), Math.abs(cb)) + at) return false;
    const b = this.body;
    if (b) { this.bodyNodes(b); return b.converged(c); }
    return true;
  }
  stampA(c: Ctx) {
    const [d, , s] = this.n, g = this.gi();
    if (this.rg > 0) stG(c, this.n[1], g, 1 / this.rg);
    if (this.cgsX > 0) stG(c, g, s, this.ccgs.k(c) * this.cgsX);
    if (this.cgdX > 0) stG(c, g, d, this.ccgd.k(c) * this.cgdX);
  }
  stampZ(c: Ctx) {
    const [d, , s] = this.n, g = this.gi();
    if (this.cgsX > 0) stI(c, g, s, this.ccgs.hist(c, this.cgsX * this.ccgs.v));
    if (this.cgdX > 0) stI(c, g, d, this.ccgd.hist(c, this.cgdX * this.ccgd.v));
  }
  accept(c: Ctx) {
    // mos.rs pin_currents: the current into each terminal from the last load's linearisation (exact at convergence)
    const n = this.nodes6(), it = [0, 0, 0, 0, 0, 0], sv = this.sv;
    for (let k = 0; k < 22; k++) it[MOS_STAMPS[k][0]] += sv[k] * nv(c, n[MOS_STAMPS[k][1]]);
    for (let k = 0; k < 6; k++) it[k] -= this.rhs[k];
    const [d, , s] = this.n, g = n[1];
    let id = it[0] + (n[4] === d ? it[4] : 0), is = it[2] + (n[5] === s ? it[5] : 0), ig = it[1];
    const ib = it[3];
    if (this.cgsX > 0) { const v = nv(c, g) - nv(c, s); this.ccgs.accept(c, this.cgsX * v, this.cgsX * this.ccgs.v, v); ig += this.ccgs.i; is -= this.ccgs.i; }
    if (this.cgdX > 0) { const v = nv(c, g) - nv(c, d); this.ccgd.accept(c, this.cgdX * v, this.cgdX * this.ccgd.v, v); ig += this.ccgd.i; id -= this.ccgd.i; }
    if (this.curve) { const v = nv(c, g) - nv(c, d); this.ccgd.accept(c, this.qgd(v), this.qgdLast(), v); ig += this.ccgd.i; id -= this.ccgd.i; }
    const b = this.body;
    if (b) {
      this.bodyNodes(b); b.accept(c);
      if (this.ty < 0) { id += b.pinI[0]; is += b.pinI[1]; } else { is += b.pinI[0]; id += b.pinI[1]; }
    }
    // the converged point becomes ngspice's state1 for the Meyer charges
    this.vgs1 = this.vgs; this.vds1 = this.vds; this.vbs1 = this.vbs; this.cap1[0] = this.cap[0]; this.cap1[1] = this.cap[1]; this.cap1[2] = this.cap[2];
    if (this.hasQ) for (const q of this.qs) q.accept();
    if (this.n.length >= 4) { this.pinI[0] = id; this.pinI[1] = ig; this.pinI[2] = is; this.pinI[3] = ib; }
    else { this.pinI[0] = id; this.pinI[1] = ig; this.pinI[2] = is + ib; }
  }
  lte(c: Ctx, o: LteRec) {
    if (this.hasQ) for (const q of this.qs) recState(c, o, c.dc ? q.q1 : q.q0, q.c0);
    const b = this.body;
    if (b) { this.bodyNodes(b); b.lte(c, o); }
    const [d, , s] = this.n, g = this.gi();
    if (this.cgsX > 0) this.ccgs.rec(c, o, this.cgsX * (nv(c, g) - nv(c, s)), this.cgsX * this.ccgs.v);
    if (this.cgdX > 0) this.ccgd.rec(c, o, this.cgdX * (nv(c, g) - nv(c, d)), this.cgdX * this.ccgd.v);
    if (this.curve) this.ccgd.rec(c, o, this.qgd(nv(c, g) - nv(c, d)), this.qgdLast());
  }
  save() {
    return {
      v: [this.vgs, this.vds, this.vbs, this.von, this.vgs1, this.vds1, this.vbs1, this.cap1[0], this.cap1[1], this.cap1[2], this.ccgs.v, this.ccgs.i, this.ccgs.q2, this.ccgd.v, this.ccgd.i, this.ccgd.q2],
      q: this.qs.map(q => [q.q1, q.c1, q.q2]), b: this.body ? this.body.save() : null,
    };
  }
  restore(s: any) {
    if (!s || !Array.isArray(s.v)) return;
    [this.vgs, this.vds, this.vbs, this.von, this.vgs1, this.vds1, this.vbs1] = s.v;
    this.cap1 = s.v.slice(7, 10);
    [this.ccgs.v, this.ccgs.i, this.ccgs.q2, this.ccgd.v, this.ccgd.i, this.ccgd.q2] = s.v.slice(10, 16);
    if (Array.isArray(s.q)) s.q.forEach((x: number[], k: number) => { if (this.qs[k]) [this.qs[k].q1, this.qs[k].c1, this.qs[k].q2] = x; });
    if (this.body && s.b !== null && s.b !== undefined) this.body.restore(s.b);
  }
  /** the state a turned-down step goes back to: what save() holds, in one kept array (the engine takes it at the start
   *  of every try of a step and uses it only within that try; save() made eight arrays and an object each time) */
  private sb = new Float64Array(31);
  snap(): any {
    const b = this.sb, q = this.qs;
    b[0] = this.vgs; b[1] = this.vds; b[2] = this.vbs; b[3] = this.von; b[4] = this.vgs1; b[5] = this.vds1; b[6] = this.vbs1;
    b[7] = this.cap1[0]; b[8] = this.cap1[1]; b[9] = this.cap1[2];
    b[10] = this.ccgs.v; b[11] = this.ccgs.i; b[12] = this.ccgs.q2; b[13] = this.ccgd.v; b[14] = this.ccgd.i; b[15] = this.ccgd.q2;
    for (let k = 0; k < 5; k++) { b[16 + 3 * k] = q[k].q1; b[17 + 3 * k] = q[k].c1; b[18 + 3 * k] = q[k].q2; }
    return this.body ? [b, this.body.snap()] : [b, null];
  }
  unsnap(s: any) {
    const b = s[0] as Float64Array, q = this.qs;
    this.vgs = b[0]; this.vds = b[1]; this.vbs = b[2]; this.von = b[3]; this.vgs1 = b[4]; this.vds1 = b[5]; this.vbs1 = b[6];
    this.cap1 = [b[7], b[8], b[9]];
    this.ccgs.v = b[10]; this.ccgs.i = b[11]; this.ccgs.q2 = b[12]; this.ccgd.v = b[13]; this.ccgd.i = b[14]; this.ccgd.q2 = b[15];
    for (let k = 0; k < 5; k++) { q[k].q1 = b[16 + 3 * k]; q[k].c1 = b[17 + 3 * k]; q[k].q2 = b[18 + 3 * k]; }
    if (this.body && s[1] !== null && s[1] !== undefined) this.body.unsnap(s[1]);
  }
  nlDesc(c: Ctx) { return `drain ${nv(c, this.n[0]).toFixed(3)} V, gate ${nv(c, this.n[1]).toFixed(3)} V, source ${nv(c, this.n[2]).toFixed(3)} V`; }
}
type MosIds = [number, number, number, number, number, number];
/** mos.rs ids2 (ngspice mos2load.c moseq2, Grove-Frohman): LAMBDA, DELTA, UCRIT / UEXP mobility, VMAX (Baum quartic),
 *  XJ, NEFF, NFS weak inversion; (cdrain, gm, gds, gmbs, von, vdsat) in the mode-swapped frame. A vdsat the quartic puts
 *  below zero is held at zero (mos.rs: BetterSPICE differs from ngspice there on purpose, docs/DEVICES.md) */
function mosIds2(md: Record<string, number>, t: Record<string, number>, ty: number, lvgs: number, lvds: number, lvbs: number): MosIds {
  const SIG1 = [1, -1, 1, -1], SIG2 = [1, 1, -1, -1];
  const vt = t.vt, leff = t.leff, unscaledOx = t.cox * leff * md.w, oxideCap = unscaledOx * md.mult, betaInst = t.beta, gamma = t.gamma;
  const nsub = Number.isFinite(md.nsub) && md.nsub * 1e6 > 1.45e16 && t.cox !== 0 ? md.nsub : 0;
  const xd = t.xd, xj = md.xj, nfs = md.nfs, vmax = md.vmax;
  let xlamda = md.lambda;
  const tphi = t.tphi, phiMinVbs = tphi - lvbs;
  let sarg1: number, dsrgdb: number, d2sdb2: number, sphi: number, sphi3: number;
  if (lvbs <= 0) { sarg1 = Math.sqrt(phiMinVbs); dsrgdb = -0.5 / sarg1; d2sdb2 = 0.5 * dsrgdb / phiMinVbs; }
  else { sphi = Math.sqrt(tphi); sphi3 = tphi * sphi; sarg1 = sphi / (1 + 0.5 * lvbs / tphi); const tmp = sarg1 / sphi3; dsrgdb = -0.5 * sarg1 * tmp; d2sdb2 = -dsrgdb * tmp; }
  let barg: number, dbrgdb: number, d2bdb2: number;
  if (lvbs - lvds <= 0) { barg = Math.sqrt(phiMinVbs + lvds); dbrgdb = -0.5 / barg; d2bdb2 = 0.5 * dbrgdb / (phiMinVbs + lvds); }
  else { sphi = Math.sqrt(tphi); sphi3 = tphi * sphi; barg = sphi / (1 + 0.5 * (lvbs - lvds) / tphi); const tmp = barg / sphi3; dbrgdb = -0.5 * barg * tmp; d2bdb2 = -dbrgdb * tmp; }
  const factor = 0.125 * md.delta * 2 * Math.PI * M_EPSSIL / unscaledOx * leff;
  const eta = 1 + factor;
  const vbin = t.tvbi * ty + factor * phiMinVbs;
  let gamasd: number, dgddvb: number, dgdvds = 0, dgddb2 = 0, d2gdvbvd = 0;
  if (gamma > 0 || nsub > 0) {
    const xwd = xd * barg, xws = xd * sarg1;
    let argss = 0, argsd = 0, dbargs = 0, dbargd = 0, argxs = 0, argxd = 0, args = 0, argd = 0;
    if (xj > 0) {
      const tmp = 2 / xj;
      argxs = 1 + xws * tmp; argxd = 1 + xwd * tmp; args = Math.sqrt(argxs); argd = Math.sqrt(argxd);
      const tmp2 = 0.5 * xj / leff;
      argss = tmp2 * (args - 1); argsd = tmp2 * (argd - 1);
    }
    gamasd = gamma * (1 - argss - argsd);
    const dbxwd = xd * dbrgdb, dbxws = xd * dsrgdb;
    if (xj > 0) {
      const tmp = 0.5 / leff;
      dbargs = tmp * dbxws / args; dbargd = tmp * dbxwd / argd;
      const d2ss = 0.5 * xd / (leff * args) * (d2sdb2 - xd * dsrgdb * dsrgdb / (xj * argxs));
      const d2sd = 0.5 * xd / (leff * argd) * (d2bdb2 - xd * dbrgdb * dbrgdb / (xj * argxd));
      dgddb2 = -gamma * (d2ss + d2sd); d2gdvbvd = gamma * d2sd;
    }
    dgddvb = -gamma * (dbargs + dbargd);
    if (xj > 0) { const ddxwd = -dbxwd; dgdvds = -gamma * 0.5 * ddxwd / (leff * argd); }
  } else { gamasd = gamma; dgddvb = 0; }
  let von = vbin + gamasd * sarg1;
  const vth = von;
  let vdsat = 0, xn = 0, argg = 0, vgst: number;
  if (nfs !== 0 && oxideCap !== 0) {
    const cfs = M_CHARGE * nfs * 1e4, cdonco = -(gamasd * dsrgdb + dgddvb * sarg1) + factor;
    xn = 1 + cfs / unscaledOx * md.w * leff + cdonco;
    const tmp = vt * xn;
    von += tmp; argg = 1 / tmp; vgst = lvgs - von;
  } else {
    vgst = lvgs - von;
    if (lvgs <= vbin) return [0, 0, 0, 0, von, vdsat];
  }
  const sarg3 = sarg1 * sarg1 * sarg1, sbiarg = Math.sqrt(t.tbulkpot);
  let gammad = gamasd, dgdvbs = dgddvb;
  let body = barg * barg * barg - sarg3;
  let gdbdv = 2 * gammad * (barg * barg * dbrgdb - sarg1 * sarg1 * dsrgdb);
  let dodvbs = -factor + dgdvbs * sarg1 + gammad * dsrgdb, dodvds = dgdvds * sarg1, dxndvb = 0, dxndvd = 0;
  if (nfs !== 0 && oxideCap !== 0) {
    dxndvb = -(2 * dgdvbs * dsrgdb + gammad * d2sdb2 + dgddb2 * sarg1);
    dodvbs += vt * dxndvb;
    dxndvd = -(dgdvds * dsrgdb + d2gdvbvd * sarg1);
    dodvds = dgdvds * sarg1 + vt * dxndvd;
  }
  const uo = Number.isFinite(md.uo) ? md.uo : 600;
  let ufact = 1, ueff = uo * 1e-4, dudvgs = 0, dudvds = 0, dudvbs = 0;
  if (oxideCap > 0) {
    const udenom = vgst, tmp = md.ucrit * 100 * M_EPSSIL / t.cox;
    if (udenom > tmp) {
      const uf = Math.exp(md.uexp * Math.log(tmp / udenom));
      ufact = uf; ueff = uo * 1e-4 * uf; dudvgs = -uf * md.uexp / udenom; dudvds = md.uexp * uf * dodvds / vgst; dudvbs = md.uexp * uf * dodvbs / vgst;
    }
  }
  // saturation voltage (Grove-Frohman)
  let vgsx = lvgs;
  gammad = gamasd / eta; dgdvbs = dgddvb;
  if (nfs !== 0 && oxideCap !== 0) vgsx = Math.max(lvgs, von);
  let dsdvgs: number, dsdvbs: number, vdsatClamped = false;
  // d vdsat / d vds (through gammad and, with VMAX, the mobility) and d vdsat / d vgsx, exact: for gm, gds and gmbs
  // (mos.rs ids2, OR1-3 / FX4; ngspice's mos2load.c has neither)
  let dsdvds = 0, dsdvx = 0;
  if (gammad > 0) {
    const gammd2 = gammad * gammad, argv = (vgsx - vbin) / eta + phiMinVbs;
    if (argv <= 0) { vdsat = 0; dsdvgs = 0; dsdvbs = 0; }
    else {
      const arg1 = Math.sqrt(1 + 4 * argv / gammd2);
      vdsat = (vgsx - vbin) / eta + gammd2 * (1 - arg1) / 2;
      const held = vdsat < 0;
      vdsat = Math.max(vdsat, 0);
      dsdvgs = (1 - 1 / arg1) / eta;
      dsdvbs = (gammad * (1 - arg1) + 2 * argv / (gammad * arg1)) / eta * dgdvbs + 1 / arg1 + factor * dsdvgs;
      // vdsat held at 0 does not move (gm keeps ngspice's dsdvgs; gds and gmbs exact)
      if (held) dsdvbs = 0;
      else { dsdvds = (gammad * (1 - arg1) + 2 * argv / (gammad * arg1)) / eta * dgdvds; dsdvx = (1 - 1 / arg1) / eta; }
    }
  } else { vdsat = Math.max((vgsx - vbin) / eta, 0); dsdvgs = 1; dsdvbs = 0; if (vdsat > 0) dsdvx = 1 / eta; }
  let dsdvbQ: number | null = null;
  // without a root of the quartic vdsat stays the value above, and so do its derivatives
  const dsdvbsNv = dsdvbs;
  if (vmax > 0) {
    const v1 = (vgsx - vbin) / eta + phiMinVbs, v2 = phiMinVbs, xv = vmax * leff / ueff;
    const a1 = gammad / 0.75, b1 = -2 * (v1 + xv), c1 = -2 * gammad * xv, d1 = 2 * v1 * (v2 + xv) - v2 * v2 - 4 / 3 * gammad * sarg3;
    const a = -b1, b = a1 * c1 - 4 * d1, c = -d1 * (a1 * a1 - 4 * b1) - c1 * c1;
    const r = -a * a / 3 + b, s = 2 * a * a * a / 27 - a * b / 3 + c, r3 = r * r * r, s2 = s * s, p = s2 / 4 + r3 / 27, p0 = Math.abs(p), p2 = Math.sqrt(p0);
    let y3: number;
    if (p < 0) {
      let ro = Math.sqrt(s2 / 4 + p0);
      ro = Math.exp(Math.log(ro) / 3);
      const fi = Math.atan(-2 * p2 / s);
      y3 = 2 * ro * Math.cos(fi / 3) - a / 3;
    } else {
      const p3 = Math.log(Math.abs(-s / 2 + p2)) / 3, p4 = Math.log(Math.abs(-s / 2 - p2)) / 3;
      y3 = Math.exp(p3) + Math.exp(p4) - a / 3;
    }
    const x4: number[] = [];
    const a3 = Math.sqrt(a1 * a1 / 4 - b1 + y3), b3 = Math.sqrt(y3 * y3 / 4 - d1);
    for (let i = 0; i < 4; i++) {
      const a4 = a1 / 2 + SIG1[i] * a3, b4 = y3 / 2 + SIG2[i] * b3, delta4 = a4 * a4 / 4 - b4;
      if (delta4 < 0) continue;
      const tmp = Math.sqrt(delta4);
      x4.push(-a4 / 2 + tmp); x4.push(-a4 / 2 - tmp);
    }
    let jknt = 0, xvalid = 0;
    for (const x of x4) {
      if (x <= 0) continue;
      const poly = x * x * x * x + a1 * x * x * x + b1 * x * x + c1 * x + d1;
      if (Math.abs(poly) > 1e-6) continue;
      jknt++;
      if (jknt <= 1) xvalid = x;
      if (x > xvalid) continue;
      xvalid = x;
    }
    if (jknt > 0) {
      vdsat = xvalid * xvalid - phiMinVbs;
      // vdsat = x^2 - phiMinVbs with P(x) = 0: the exact derivatives of the root (implicit function), as mos.rs ids2
      const x = xvalid, dpdx = 4 * x * x * x + 3 * a1 * x * x + 2 * b1 * x + c1;
      if (dpdx !== 0) {
        // the root's change for changes of (v1, v2, xv, gammad, sarg3)
        const droot = (dv1: number, dv2: number, dxv: number, dgam: number, ds3: number) => {
          const da1 = dgam / 0.75, db1 = -2 * (dv1 + dxv), dc1 = -2 * (dgam * xv + gammad * dxv);
          const dd1 = 2 * dv1 * (v2 + xv) + 2 * v1 * (dv2 + dxv) - 2 * v2 * dv2 - 4 / 3 * (dgam * sarg3 + gammad * ds3);
          return -(x * x * x * da1 + x * x * db1 + x * dc1 + dd1) / dpdx;
        };
        const dxvD = -xv * dudvds / ufact, dxvB = -xv * dudvbs / ufact;
        dsdvds = 2 * x * droot(0, 0, dxvD, dgdvds / eta, 0);
        dsdvx = 2 * x * droot(1 / eta, 0, -xv * dudvgs / ufact, 0, 0);
        dsdvbQ = 2 * x * droot(factor / eta - 1, -1, dxvB, dgdvbs / eta, 3 * sarg1 * sarg1 * dsrgdb) + 1;
      }
    }
    // below the threshold the quartic's positive root continues the saturation root through zero: no inversion charge
    // anywhere in the channel, so vdsat is held at zero (mos.rs, docs/DEVICES.md MOSFET level 2)
    if (vdsat < 0) { vdsat = 0; vdsatClamped = true; dsdvds = 0; dsdvx = 0; }
  }
  // effective channel length
  let bsarg = 0, dbsrdb = 0, bodys = 0, gdbdvs = 0, dldvgs: number, dldvds: number, dldvbs: number, skip610 = true;
  // d clfact / d vds, d vbs, d vdsat and d vgs, exact (mos.rs ids2 dcl_d, dcl_b, dcl_s, dcl_g: for gm, gds and gmbs)
  let dclD = 0, dclB = 0, dclS = 0, dclG = 0;
  if (lvds !== 0) {
    gammad = gamasd;
    if (lvbs - vdsat <= 0) { bsarg = Math.sqrt(vdsat + phiMinVbs); dbsrdb = -0.5 / bsarg; }
    else { sphi = Math.sqrt(tphi); sphi3 = tphi * sphi; bsarg = sphi / (1 + 0.5 * (lvbs - vdsat) / tphi); dbsrdb = -0.5 * bsarg * bsarg / sphi3; }
    bodys = bsarg * bsarg * bsarg - sarg3;
    gdbdvs = 2 * gammad * (bsarg * bsarg * dbsrdb - sarg1 * sarg1 * dsrgdb);
    let dldsat = 0;
    if (vmax <= 0) {
      if (!(nsub === 0 || xlamda > 0)) {
        const argv = (lvds - vdsat) / 4, sargv = Math.sqrt(1 + argv * argv), arg1 = Math.sqrt(argv + sargv), xlfact = xd / (leff * lvds);
        xlamda = xlfact * arg1; dldsat = lvds * xlamda / (8 * sargv); skip610 = false;
        dclD = -dldsat * (1 - dsdvds); dclB = dldsat * dsdvbs; dclS = dldsat; dclG = dldsat * dsdvx;
      }
    } else {
      const argv = (vgsx - vbin) / eta - vdsat, xdv = xd / Math.sqrt(md.neff), xlv = vmax * xdv / (2 * ueff);
      const vqchan = argv - gammad * bsarg, dqdsat = -1 + gammad * dbsrdb, vl = vmax * leff;
      const dfunds = vl * dqdsat - ueff * vqchan, dfundg = (vl - ueff * vdsat) / eta;
      const dfundb = -vl * (1 + dqdsat - factor / eta) + ueff * (gdbdvs - dgdvbs * bodys / 1.5) / eta;
      dsdvgs = -dfundg / dfunds; dsdvbs = -dfundb / dfunds;
      // gmbs: the exact derivative of the quartic's root (gm keeps ngspice's dsdvgs)
      let dsdvbsX = dsdvbQ ?? dsdvbsNv;
      if (vdsatClamped) { dsdvgs = 0; dsdvbs = 0; dsdvbsX = 0; }
      if (!(nsub === 0 || xlamda > 0)) {
        const argv2 = Math.max(lvds - vdsat, 0), xls = Math.sqrt(xlv * xlv + argv2);
        dldsat = xdv / (2 * xls);
        const xlfact = xdv / (leff * lvds);
        xlamda = xlfact * (xls - xlv); dldsat /= leff; skip610 = false;
        // xlamda vds = xdv / leff (xls - xlv): through vds - vdsat (zero below vdsat, where it is clamped) and xlv
        const kd = lvds - vdsat > 0 ? dldsat : 0, kx = xdv / leff * (xlv / xls - 1);
        dclD = -(kd * (1 - dsdvds) - kx * xlv * dudvds / ufact);
        dclB = -(-kd * dsdvbsX - kx * xlv * dudvbs / ufact);
        dclS = kd;
        dclG = kd * dsdvx + kx * xlv * dudvgs / ufact;
      }
      dsdvbs = dsdvbsX;
    }
    if (!skip610) { dldvgs = dldsat * dsdvgs; dldvds = -xlamda + dldsat; dldvbs = dldsat * dsdvbs; }
    else { dldvgs = 0; dldvds = 0; dldvbs = 0; }
  } else { dldvgs = 0; dldvds = 0; dldvbs = 0; }
  // channel shortening at punch-through
  let xwb = xd * sbiarg;
  const xld = leff - xwb;
  let clfact = 1 - xlamda * lvds;
  dldvds = -xlamda - dldvds;
  if (skip610) { dclD = -xlamda; dclB = 0; dclS = 0; dclG = 0; }
  let xleff = leff * clfact;
  const deltal = xlamda * lvds * leff;
  if (nsub === 0) xwb = 0.25e-6;
  if (xleff < xwb) {
    xleff = xwb / (1 + (deltal - xld) / xwb);
    clfact = xleff / leff;
    const dfact = xleff * xleff / (xwb * xwb);
    dldvgs *= dfact; dldvds *= dfact; dldvbs *= dfact;
    dclD *= dfact; dclB *= dfact; dclS *= dfact; dclG *= dfact;
  }
  const beta1 = betaInst * ufact / clfact;
  gammad = gamasd; dgdvbs = dgddvb;
  // the gamma terms of gds and of the vdsat terms: gammad b (b = barg or bsarg), on the linearised branch of a
  // forward-biased bulk -2 gammad b^2 db/dvbs (mos.rs gb_barg, gb_bsarg)
  const gbBarg = lvbs - lvds <= 0 ? gammad * barg : -2 * gammad * barg * barg * dbrgdb;
  const gbBsarg = lvbs - vdsat <= 0 ? gammad * bsarg : -2 * gammad * bsarg * bsarg * dbsrdb;
  if (lvds <= 1e-10) {
    if (lvgs <= von) {
      if (nfs === 0 || oxideCap === 0) return [0, 0, 0, 0, von, vdsat];
      return [0, 0, beta1 * (von - vbin - gammad * sarg1) * Math.exp(argg * (lvgs - von)), 0, von, vdsat];
    }
    return [0, 0, beta1 * (lvgs - vbin - gammad * sarg1), 0, von, vdsat];
  }
  const weak = nfs !== 0 && oxideCap !== 0, strong = weak ? lvgs > von : lvgs > vbin;
  // "goto doneval" with cdrain etc. unset: ngspice keeps the zero-initialised values
  if (!strong && !weak) return [0, 0, 0, 0, von, vdsat];
  if (!strong) {
    // subthreshold
    if (vdsat <= 0) return [0, 0, 0, 0, von, vdsat];
    const vdson = Math.min(vdsat, lvds);
    if (lvds > vdsat) { barg = bsarg; dbrgdb = dbsrdb; body = bodys; gdbdv = gdbdvs; }
    const cdson = beta1 * ((von - vbin - eta * vdson * 0.5) * vdson - gammad * body / 1.5);
    const didvdsX = beta1 * (von - vbin - eta * vdson - (lvds > vdsat ? gbBsarg : gbBarg));
    const expg = Math.exp(argg * (lvgs - von)), cdrain = cdson * expg, gmw = cdrain * argg;
    // gm, exact (mos.rs, FX4): vgsx = von here, so cdson does not move with vgs: gm is the exponential's alone
    const gm = gmw;
    const tmp = gmw * (lvgs - von) / xn;
    // gds and gmbs, exact (mos.rs, OR1-3): cdson moves with von (explicitly, through vdsat and the channel length)
    const sat = lvds > vdsat;
    const dcdvon = beta1 * vdson + (sat ? didvdsX * dsdvx : 0) - cdson * dclS * dsdvx / clfact;
    const gdsonX = -cdson * dclD / clfact - beta1 * dgdvds * body / 1.5 + (sat ? didvdsX * dsdvds : didvdsX);
    const gbsonX = -cdson * dclB / clfact + beta1 * (factor * vdson - dgdvbs * body / 1.5 - gdbdv) + (sat ? didvdsX * dsdvbs : 0);
    const gds = (gdsonX + dcdvon * dodvds) * expg - gmw * dodvds - tmp * dxndvd;
    const gmbs = (gbsonX + dcdvon * dodvbs) * expg - gmw * dodvbs - tmp * dxndvb;
    return [cdrain, gm, gds, gmbs, von, vdsat];
  }
  let cdrain: number, gm: number, gds: number, gmbs: number;
  if (lvds <= vdsat) {
    cdrain = beta1 * ((lvgs - vbin - eta * lvds / 2) * lvds - gammad * body / 1.5);
    gm = cdrain * (dudvgs / ufact - dclG / clfact) + beta1 * lvds;
    gds = cdrain * (dudvds / ufact - dclD / clfact) + beta1 * (lvgs - vbin - eta * lvds - gbBarg - dgdvds * body / 1.5);
    gmbs = cdrain * (dudvbs / ufact - dclB / clfact) - beta1 * (gdbdv + dgdvbs * body / 1.5 - factor * lvds);
  } else {
    cdrain = beta1 * ((lvgs - vbin - eta * vdsat / 2) * vdsat - gammad * bodys / 1.5);
    // d cdrain / d vdsat: the vdsat terms of gm, gds and gmbs (exact, mos.rs)
    const didvs = beta1 * (lvgs - vbin - eta * vdsat - gbBsarg);
    gm = cdrain * (dudvgs / ufact - dclG / clfact) + beta1 * vdsat + didvs * dsdvx;
    gds = cdrain * (dudvds / ufact - dclD / clfact) - beta1 * dgdvds * bodys / 1.5 + didvs * dsdvds;
    gmbs = cdrain * (dudvbs / ufact - dclB / clfact) - beta1 * (gdbdvs + dgdvbs * bodys / 1.5 - factor * vdsat) + didvs * dsdvbs;
  }
  return [cdrain, gm, gds, gmbs, von, vdsat];
}
/** mos.rs ids3 (ngspice mos3load.c moseq3, semi-empirical): THETA, ETA, KAPPA, VMAX, XJ, NFS, DELTA (narrow width) */
function mosIds3(md: Record<string, number>, t: Record<string, number>, ty: number, lvgs: number, lvds: number, lvbs: number): MosIds {
  const coeff0 = 0.0631353, coeff1 = 0.8013292, coeff2 = -0.01110777;
  const vt = t.vt, leff = t.leff, weff = t.weff, oxideCap = t.oxcap;
  let beta = t.beta, vdsat = 0;
  const oneoverxl = 1 / leff, eta = md.eta * 8.15e-22 / (t.cox * leff * leff * leff);
  let phibs: number, sqphbs: number, dsqdvb: number;
  if (lvbs <= 0) { phibs = t.tphi - lvbs; sqphbs = Math.sqrt(phibs); dsqdvb = -0.5 / sqphbs; }
  else { const sqphis = Math.sqrt(t.tphi), sqphs3 = t.tphi * sqphis; sqphbs = sqphis / (1 + lvbs / (t.tphi + t.tphi)); phibs = sqphbs * sqphbs; dsqdvb = -phibs / (sqphs3 + sqphs3); }
  let fshort: number, dfsdvb: number;
  if (md.xj !== 0 && t.coeffDep !== 0) {
    const wps = t.coeffDep * sqphbs, oneoverxj = 1 / md.xj, xjonxl = md.xj * oneoverxl, djonxj = md.ld * oneoverxj, wponxj = wps * oneoverxj;
    const wconxj = coeff0 + coeff1 * wponxj + coeff2 * wponxj * wponxj, arga = wconxj + djonxj, argc = wponxj / (1 + wponxj), argb = Math.sqrt(1 - argc * argc);
    fshort = 1 - xjonxl * (arga * argb - djonxj);
    const dwpdvb = t.coeffDep * dsqdvb, dadvb = (coeff1 + coeff2 * (wponxj + wponxj)) * dwpdvb * oneoverxj, dbdvb = -argc * argc * (1 - argc) * dwpdvb / (argb * wps);
    dfsdvb = -xjonxl * (dadvb * argb + arga * dbdvb);
  } else { fshort = 1; dfsdvb = 0; }
  const gamma = t.gamma, narrow = t.narrow3, gammas = gamma * fshort, fbodys = 0.5 * gammas / (sqphbs + sqphbs), fbody = fbodys + narrow / weff, onfbdy = 1 / (1 + fbody);
  const dfbdvb = -fbodys * dsqdvb / sqphbs + fbodys * dfsdvb / fshort;
  // d phibs / d vbs is -1 for vbs <= 0; with the bulk forward-biased phibs = sqphbs^2 (mos.rs ids3, OR1-2)
  const qbonco = gammas * sqphbs + narrow * phibs / weff;
  const dqbdvb = lvbs <= 0 ? gammas * dsqdvb + gamma * dfsdvb * sqphbs - narrow / weff : gammas * dsqdvb + gamma * dfsdvb * sqphbs + narrow * 2 * sqphbs * dsqdvb / weff;
  const vbix = t.tvbi * ty - eta * lvds, vth = vbix + qbonco, dvtdvd = -eta, dvtdvb = dqbdvb;
  let von = vth, xn = 0, dxndvb = 0, dvodvd = 0, dvodvb = 0;
  if (md.nfs !== 0) {
    const csonco = M_CHARGE * md.nfs * 1e4 * leff * weff * md.mult / oxideCap, cdonco = qbonco / (phibs + phibs);
    xn = 1 + csonco + cdonco; von = vth + vt * xn;
    dxndvb = dqbdvb / (phibs + phibs) - qbonco * dsqdvb / (phibs * sqphbs);
    dvodvd = dvtdvd; dvodvb = dvtdvb + vt * dxndvb;
  } else if (lvgs <= von) return [0, 0, 0, 0, von, vdsat];
  const vgsx = Math.max(lvgs, von), onfg = 1 + md.theta * (vgsx - vth), fgate = 1 / onfg, us = t.tuo * 1e-4 * fgate;
  const dfgdvg = -md.theta * fgate * fgate, dfgdvd = -dfgdvg * dvtdvd, dfgdvb = -dfgdvg * dvtdvb;
  vdsat = (vgsx - vth) * onfbdy;
  let dvsdvg: number, dvsdvd: number, dvsdvb: number, onvdsc = 0;
  if (md.vmax <= 0) { dvsdvg = onfbdy; dvsdvd = -dvsdvg * dvtdvd; dvsdvb = -dvsdvg * dvtdvb - vdsat * dfbdvb * onfbdy; }
  else {
    const vdsc = leff * md.vmax / us;
    onvdsc = 1 / vdsc;
    const arga = (vgsx - vth) * onfbdy, argb = Math.sqrt(arga * arga + vdsc * vdsc);
    vdsat = arga + vdsc - argb;
    const dvsdga = (1 - arga / argb) * onfbdy;
    dvsdvg = dvsdga - (1 - vdsc / argb) * vdsc * dfgdvg * onfg;
    dvsdvd = -dvsdvg * dvtdvd; dvsdvb = -dvsdvg * dvtdvb - arga * dvsdga * dfbdvb;
  }
  const vdsx = Math.min(lvds, vdsat);
  if (vdsx === 0) {
    // line900
    beta *= fgate;
    let gds = beta * (vgsx - vth);
    if (md.nfs !== 0 && lvgs < von) gds *= Math.exp((lvgs - von) / (vt * xn));
    return [0, 0, gds, 0, von, vdsat];
  }
  const cdo = vgsx - vth - 0.5 * (1 + fbody) * vdsx, dcodvb = -dvtdvb - 0.5 * dfbdvb * vdsx, cdnorm = cdo * vdsx;
  let gm = vdsx, gds = lvds > vdsat ? -dvtdvd * vdsx : vgsx - vth - (1 + fbody + dvtdvd) * vdsx, gmbs = dcodvb * vdsx;
  // in saturation with VMAX vdsx = vdsat lies below cdnorm's stationary point: cdnorm and fdrain change with it (mos.rs)
  const satVmax = lvds > vdsat && md.vmax > 0;
  if (satVmax) { const dcndvx = vgsx - vth - (1 + fbody) * vdsx; gm += dcndvx * dvsdvg; gds += dcndvx * dvsdvd; gmbs += dcndvx * dvsdvb; }
  const cd1 = beta * cdnorm;
  beta *= fgate;
  let cdrain = beta * cdnorm;
  gm = beta * gm + dfgdvg * cd1; gds = beta * gds + dfgdvd * cd1; gmbs = beta * gmbs + dfgdvb * cd1;
  let fdrain = 0, dfddvg = 0, dfddvd = 0, dfddvb = 0;
  if (md.vmax > 0) {
    fdrain = 1 / (1 + vdsx * onvdsc);
    const fd2 = fdrain * fdrain, arga = fd2 * vdsx * onvdsc * onfg;
    dfddvg = -dfgdvg * arga; dfddvd = lvds > vdsat ? -dfgdvd * arga : -dfgdvd * arga - fd2 * onvdsc; dfddvb = -dfgdvb * arga;
    // fdrain = 1 / (1 + vdsat / vdsc): its dependence through vdsat
    if (satVmax) { const fdvx = fd2 * onvdsc; dfddvg -= fdvx * dvsdvg; dfddvd -= fdvx * dvsdvd; dfddvb -= fdvx * dvsdvb; }
    gm = fdrain * gm + dfddvg * cdrain; gds = fdrain * gds + dfddvd * cdrain; gmbs = fdrain * gmbs + dfddvb * cdrain;
    cdrain *= fdrain;
  }
  // channel length modulation
  const alpha = t.alpha, kappa = md.kappa;
  // delxl, dldvd (vds at fixed vdsat and emax), ddldvg / ddldvd / ddldvb (through emax), dldsat (through vdsat): the exact
  // partial derivatives (mos.rs ids3, OR1-2)
  let clm: [number, number, number, number, number, number] | null = null;
  if (lvds <= vdsat) {
    if (!(md.vmax > 0 || alpha === 0)) {
      let arga = lvds / vdsat, delxl = Math.sqrt(kappa * alpha * vdsat / 8);
      const dldvd = 4 * delxl * arga * arga * arga / vdsat;
      arga *= arga; arga *= arga; delxl *= arga;
      // delxl = sqrt(kappa alpha vdsat / 8) (vds / vdsat)^4: d / d vdsat = -3.5 delxl / vdsat
      clm = [delxl, dldvd, 0, 0, 0, -3.5 * delxl / vdsat];
    }
  } else if (md.vmax <= 0) {
    // line510
    const delxl = Math.sqrt(kappa * alpha * (lvds - vdsat + vdsat / 8)), dldvd = 0.5 * delxl / (lvds - vdsat + vdsat / 8);
    // the argument is vds - 7/8 vdsat
    clm = [delxl, dldvd, 0, 0, 0, -0.875 * dldvd];
  } else if (alpha !== 0) {
    const cdsat = cdrain, gdsat = Math.max(cdsat * (1 - fdrain) * onvdsc, 1e-12), gdoncd = gdsat / cdsat, gdonfd = gdsat / (1 - fdrain), gdonfg = gdsat * onfg;
    const dgdvg = gdoncd * gm - gdonfd * dfddvg + gdonfg * dfgdvg, dgdvd = gdoncd * gds - gdonfd * dfddvd + gdonfg * dfgdvd, dgdvb = gdoncd * gmbs - gdonfd * dfddvb + gdonfg * dfgdvb;
    const emax = kappa * cdsat * oneoverxl / gdsat, emoncd = emax / cdsat, emongd = emax / gdsat;
    const demdvg = emoncd * gm - emongd * dgdvg, demdvd = emoncd * gds - emongd * dgdvd, demdvb = emoncd * gmbs - emongd * dgdvb;
    const arga = 0.5 * emax * alpha, argc = kappa * alpha, argb = Math.sqrt(arga * arga + argc * (lvds - vdsat)), delxl = argb - arga;
    const [dldvd, dldem] = argb !== 0 ? [argc / (argb + argb), 0.5 * (arga / argb - 1) * alpha] : [0, 0];
    clm = [delxl, dldvd, dldem * demdvg, dldem * demdvd, dldem * demdvb, -dldvd];
  }
  if (clm) {
    let [delxl, dldvd, ddldvg, ddldvd, ddldvb, dldsat] = clm;
    // line520: punch-through approximation
    if (delxl > 0.5 * leff) {
      delxl = leff - (leff * leff / (4 * delxl));
      const arga = 4 * (leff - delxl) * (leff - delxl) / (leff * leff);
      ddldvg *= arga; ddldvd *= arga; ddldvb *= arga; dldvd *= arga; dldsat *= arga;
    }
    const dlonxl = delxl * oneoverxl, xlfact = 1 / (1 - dlonxl);
    cdrain *= xlfact;
    const diddl = cdrain / (leff - delxl);
    const gds0 = diddl * dldsat;
    gm = gm * xlfact + diddl * ddldvg + gds0 * dvsdvg;
    gmbs = gmbs * xlfact + diddl * ddldvb + gds0 * dvsdvb;
    gds = gds * xlfact + diddl * (dldvd + ddldvd) + gds0 * dvsdvd;
  }
  // line700: weak inversion
  if (lvgs < von) {
    const onxn = 1 / xn, ondvt = onxn / vt, wfact = Math.exp((lvgs - von) * ondvt);
    cdrain *= wfact;
    const gms = gm * wfact, gmw = cdrain * ondvt;
    // vgsx = von here does not depend on vgs, so neither does the channel-length term (mos.rs ids3, OR1-2)
    gm = gmw;
    gds = gds * wfact + (gms - gmw) * dvodvd;
    gmbs = gmbs * wfact + (gms - gmw) * dvodvb - gmw * (lvgs - von) * onxn * dxndvb;
  }
  return [cdrain, gm, gds, gmbs, von, vdsat];
}
/** ngspice devsup.c DEVqmeyer (mos.rs qmeyer): half of the non-constant Meyer capacitances (cgs, cgd, cgb) */
function qmeyer(vgs: number, vgd: number, von: number, vdsat0: number, phi: number, cox: number): [number, number, number] {
  const vgst = vgs - von, vdsat = Math.max(vdsat0, 0.025);
  if (vgst <= -phi) return [0, 0, cox / 2];
  if (vgst <= -phi / 2) return [0, 0, -vgst * cox / (2 * phi)];
  if (vgst <= 0) {
    const capgb = -vgst * cox / (2 * phi), cgs = vgst * cox / (1.5 * phi) + cox / 3, vds = vgs - vgd;
    if (vds >= vdsat) return [cgs, 0, capgb];
    const vddif = 2 * vdsat - vds, vddif1 = vdsat - vds, vddif2 = vddif * vddif;
    return [cgs * (1 - vddif1 * vddif1 / vddif2), cgs * (1 - vdsat * vdsat / vddif2), capgb];
  }
  const vds = vgs - vgd;
  if (vdsat <= vds) return [cox / 3, 0, 0];
  const vddif = 2 * vdsat - vds, vddif1 = vdsat - vds, vddif2 = vddif * vddif;
  return [cox * (1 - vddif1 * vddif1 / vddif2) / 3, cox * (1 - vdsat * vdsat / vddif2) / 3, 0];
}

/* ------------------------------------------------------------ JFET (semi/jfet.rs, ngspice jfet with the Parker-Skellern b) */
const J_CHARGE = 1.6021766208e-19, J_BOLTZ = 1.38064852e-23, J_KOQ = J_BOLTZ / J_CHARGE, J_CTOK = 273.15, J_REFTEMP = 27 + J_CTOK;
const expC = (x: number) => Math.exp(Math.min(x, 709));
class Jfet extends Dev {
  spec: ParamSpec = {
    vto: { def: undefined }, vt0: { def: undefined }, beta: { def: 1e-3 }, lambda: { def: 0 }, rd: { def: 0, min: 0 }, rs: { def: 0, min: 0 }, cgs: { def: 0, min: 0 }, cgd: { def: 0, min: 0 },
    pb: { def: 1 }, is: { def: 1e-14 }, n: { def: 1 }, fc: { def: 0.5 }, b: { def: 1 }, tcv: { def: 0 }, vtotc: { def: undefined }, bex: { def: 0 }, betatce: { def: undefined },
    xti: { def: undefined }, eg: { def: 1.11 }, area: { def: 1 }, mult: { def: 1 }, tnom: { def: undefined }, tref: { def: undefined }, temp: { def: undefined }, dtemp: { def: 0 },
  };
  nl = true; iter = true;
  ty = 1; vto = -2; fc = 0.5;
  T: any = {};
  vgs = -1; vgd = -1;
  qgs = new JFlux(false); qgd = new JFlux(false);
  get dp() { return this.p.rd !== 0 ? this.internal[0] : this.n[0]; }
  get sp() { return this.p.rs !== 0 ? this.internal[this.p.rd !== 0 ? 1 : 0] : this.n[2]; }
  setup() {
    const p = this.p, pjf = this.part.type === 'pjf';
    this.ty = pjf ? -1 : 1;
    const v = p.vto ?? p.vt0 ?? (pjf ? 2 : -2);
    this.vto = pjf ? -v : v;
    this.fc = Math.min(p.fc, 0.95);
    this.nInternal = (p.rd !== 0 ? 1 : 0) + (p.rs !== 0 ? 1 : 0);
    // semi/jfet.rs temp_update (ngspice jfettemp.c)
    const tn = p.tnom ?? p.tref, tnom = tn !== undefined ? tn + J_CTOK : J_REFTEMP, temp = p.temp !== undefined ? p.temp + J_CTOK : J_REFTEMP + p.dtemp;
    const vtnom = J_KOQ * tnom, fact1 = tnom / J_REFTEMP, kt1 = J_BOLTZ * tnom;
    const egfet1 = 1.16 - (7.02e-4 * tnom * tnom) / (tnom + 1108);
    const arg1 = -egfet1 / (kt1 + kt1) + 1.1150877 / (J_BOLTZ * (J_REFTEMP + J_REFTEMP));
    const pbfact1 = -2 * vtnom * (1.5 * Math.log(fact1) + J_CHARGE * arg1);
    const pbo = (p.pb - pbfact1) / fact1, gmaold = (p.pb - pbo) / pbo, cjfact = 1 / (1 + 0.5 * (4e-4 * (tnom - J_REFTEMP) - gmaold));
    const xfc = Math.log(1 - this.fc), bfac = (1 - p.b) / (p.pb - this.vto);
    const vt = temp * J_KOQ, vtn = vt * p.n, fact2 = temp / J_REFTEMP, ratio1 = temp / tnom - 1;
    const tsat = p.xti !== undefined ? p.is * Math.exp(ratio1 * p.eg / vtn) * Math.pow(ratio1 + 1, p.xti) : p.is * Math.exp(ratio1 * p.eg / vtn);
    const kt = J_BOLTZ * temp, egfet = 1.16 - (7.02e-4 * temp * temp) / (temp + 1108);
    const arg = -egfet / (kt + kt) + 1.1150877 / (J_BOLTZ * (J_REFTEMP + J_REFTEMP));
    const pbfact = -2 * vt * (1.5 * Math.log(fact2) + J_CHARGE * arg), tpot = fact2 * pbo + pbfact;
    const gmanew = (tpot - pbo) / pbo, cjfact1 = 1 + 0.5 * (4e-4 * (temp - J_REFTEMP) - gmanew);
    this.T = {
      vt, tsat, tcgs: p.cgs * cjfact * cjfact1, tcgd: p.cgd * cjfact * cjfact1, tpot, cordep: this.fc * tpot,
      f1: tpot * (1 - Math.exp((1 - 0.5) * xfc)) / (1 - 0.5), f2: Math.exp((1 + 0.5) * xfc), f3: 1 - this.fc * (1 + 0.5),
      vcrit: vt * Math.log(vt / (Math.SQRT2 * tsat)),
      tthr: p.vtotc !== undefined ? this.vto + p.vtotc * (temp - tnom) : this.vto - p.tcv * (temp - tnom),
      tbeta: p.betatce !== undefined ? p.beta * Math.pow(1.01, p.betatce * (temp - tnom)) : p.beta * Math.pow(temp / tnom, p.bex), bfac,
    };
  }
  gateJ(v: number, gmin = 1e-12): [number, number] {
    const csat = this.T.tsat * this.p.area, vtn = this.T.vt * this.p.n;
    if (v < -3 * vtn) { let a = 3 * vtn / (v * Math.E); a = a * a * a; return [-csat * (1 + a) + gmin * v, csat * 3 * a / v + gmin]; }
    const e = expC(v / vtn);
    return [csat * (e - 1) + gmin * v, csat * e / vtn + gmin];
  }
  /** jfet.rs ids: (cdrain, gm, gds) */
  ids(vgs: number, vgd: number): [number, number, number] {
    const T = this.T, vds = vgs - vgd, vto = T.tthr, beta = T.tbeta * this.p.area, l = this.p.lambda, b = this.p.b;
    if (vds >= 0) {
      const vgst = vgs - vto;
      if (vgst <= 0) return [0, 0, 0];
      const betap = beta * (1 + l * vds);
      let bfac = T.bfac;
      if (vgst >= vds) {
        const apart = 2 * b + 3 * bfac * (vgst - vds), cpart = vds * (vds * (bfac * vds - b) + vgst * apart);
        return [betap * cpart, betap * vds * (apart + 3 * bfac * vgst), betap * (vgst - vds) * apart + beta * l * cpart];
      }
      bfac *= vgst;
      const cpart = vgst * vgst * (b + bfac);
      return [betap * cpart, betap * vgst * (2 * b + 3 * bfac), l * beta * cpart];
    }
    const vgdt = vgd - vto;
    if (vgdt <= 0) return [0, 0, 0];
    const betap = beta * (1 - l * vds);
    let bfac = T.bfac;
    if (vgdt + vds >= 0) {
      const apart = 2 * b + 3 * bfac * (vgdt + vds), cpart = vds * (-vds * (-bfac * vds - b) + vgdt * apart);
      const gm = betap * vds * (apart + 3 * bfac * vgdt);
      return [betap * cpart, gm, betap * (vgdt + vds) * apart - beta * l * cpart - gm];
    }
    bfac *= vgdt;
    const gm = -betap * vgdt * (2 * b + 3 * bfac), cpart = vgdt * vgdt * (b + bfac);
    return [-betap * cpart, gm, l * beta * cpart - gm];
  }
  /** jfet.rs charge: (q, capacitance) of a gate junction */
  charge(v: number, cz: number): [number, number] {
    const T = this.T, twop = T.tpot + T.tpot;
    if (v < T.cordep) { const sarg = Math.sqrt(1 - v / T.tpot); return [twop * cz * (1 - sarg), cz / sarg]; }
    const czf2 = cz / T.f2, fcpb2 = T.cordep * T.cordep;
    return [cz * T.f1 + czf2 * (T.f3 * (v - T.cordep) + (v * v - fcpb2) / (twop + twop)), czf2 * (T.f3 + v / twop)];
  }
  stampA(c: Ctx) {
    const a = this.p.area, m = this.p.mult;
    if (this.p.rd !== 0) stG(c, this.n[0], this.dp, m * a / this.p.rd);
    if (this.p.rs !== 0) stG(c, this.n[2], this.sp, m * a / this.p.rs);
  }
  stampNL(c: Ctx) {
    const ty = this.ty, m = this.p.mult, g = this.n[1], dp = this.dp, sp = this.sp, vgs = this.vgs, vgd = this.vgd, vds = vgs - vgd;
    let [cgs, ggs] = this.gateJ(vgs), [cgd, ggd] = this.gateJ(vgd);
    const [cdr, gm, gds] = this.ids(vgs, vgd);
    const [qs, capgs] = this.charge(vgs, this.T.tcgs * this.p.area), [qd, capgd] = this.charge(vgd, this.T.tcgd * this.p.area);
    const k = this.qgs.k(c), iqs = k * qs + this.qgs.hist(c), iqd = k * qd + this.qgd.hist(c);
    ggs += k * capgs; cgs += iqs; ggd += k * capgd; cgd += iqd;
    // the gate junctions (g -> source', g -> drain') and the channel (drain' -> source'), each linearised at the iterate
    stG(c, g, sp, m * ggs); stI(c, g, sp, m * ty * (cgs - ggs * vgs));
    stG(c, g, dp, m * ggd); stI(c, g, dp, m * ty * (cgd - ggd * vgd));
    stG(c, dp, sp, m * gds); stGm(c, dp, sp, g, sp, m * gm); stI(c, dp, sp, m * ty * (cdr - gm * vgs - gds * vds));
  }
  update(c: Ctx) {
    const ty = this.ty, g = nv(c, this.n[1]);
    let vgs = ty * (g - nv(c, this.sp)), vgd = ty * (g - nv(c, this.dp));
    const T = this.T;
    vgs = pnjlim(vgs, this.vgs, T.vt, T.vcrit); vgd = pnjlim(vgd, this.vgd, T.vt, T.vcrit);
    vgs = fetlim(vgs, this.vgs, T.tthr); vgd = fetlim(vgd, this.vgd, T.tthr);
    const d = Math.max(Math.abs(vgs - this.vgs), Math.abs(vgd - this.vgd));
    this.vgs = vgs; this.vgd = vgd;
    return d > 1e-6 + 1e-4 * Math.abs(vgs - vgd) ? d : 0;
  }
  accept(c: Ctx) {
    const ty = this.ty, m = this.p.mult, g = nv(c, this.n[1]);
    const vgs = ty * (g - nv(c, this.sp)), vgd = ty * (g - nv(c, this.dp));
    const [cgs] = this.gateJ(vgs), [cgd] = this.gateJ(vgd), [cdr] = this.ids(vgs, vgd);
    this.qgs.accept(c, this.charge(vgs, this.T.tcgs * this.p.area)[0]);
    this.qgd.accept(c, this.charge(vgd, this.T.tcgd * this.p.area)[0]);
    const id = m * ty * (cdr - cgd - this.qgd.v), ig = m * ty * (cgs + cgd + this.qgs.v + this.qgd.v);
    this.pinI = [id, ig, -id - ig];
  }
  lte(c: Ctx, o: LteRec) {
    const ty = this.ty, g = nv(c, this.n[1]);
    const vgs = ty * (g - nv(c, this.sp)), vgd = ty * (g - nv(c, this.dp));
    this.qgs.rec(c, o, this.charge(vgs, this.T.tcgs * this.p.area)[0]);
    this.qgd.rec(c, o, this.charge(vgd, this.T.tcgd * this.p.area)[0]);
  }
  save() { return [this.vgs, this.vgd, this.qgs.q, this.qgs.v, this.qgd.q, this.qgd.v]; }
  restore(s: any) { if (Array.isArray(s) && s.length >= 6) [this.vgs, this.vgd, this.qgs.q, this.qgs.v, this.qgd.q, this.qgd.v] = s; }
  nlDesc(c: Ctx) { return `drain ${nv(c, this.n[0]).toFixed(3)} V, gate ${nv(c, this.n[1]).toFixed(3)} V, source ${nv(c, this.n[2]).toFixed(3)} V`; }
}

/* ------------------------------------------------------------ analog ICs (behavioural) */
/** num.rs sigmoid, softplus, sclamp */
/** ics.rs od_sink: the open-drain comparator output's sink current at edge value s (1 off, 0 on): down to the target
 *  v- + (v+ - v-) s / (2 (1 - s)) (the push-pull output's level at mid edge, out of reach when off), not up except below
 *  v- as the on channel (1 - s of rout), plus 1 nS */
export function odSink(vo: number, vpos: number, vneg: number, s: number, rout: number): number {
  const vt = vneg + (vpos - vneg) * s / (2 * (1 - s) + 1e-9), x = vo - vt, y = vneg - vo;
  return (0.5 * (x + Math.sqrt(x * x + 1e-12)) - (1 - s) * 0.5 * (y + Math.sqrt(y * y + 1e-12))) / rout + 1e-9 * (vo - vneg);
}
export const sigmoid = (x: number) => (x >= 0 ? 1 / (1 + Math.exp(-x)) : Math.exp(x) / (1 + Math.exp(x)));
export const softplus = (x: number) => (x > 30 ? x : x < -30 ? Math.exp(x) : Math.log1p(Math.exp(x)));
const sclamp = (x: number, lo: number, hi: number, w: number) => (hi <= lo ? 0.5 * (lo + hi) : smin2(smax2(x, lo, Math.min(w, 0.25 * (hi - lo))), hi, Math.min(w, 0.25 * (hi - lo))));
/** device.rs FdBlock: an N-node block stamped by its linearisation at the iterate (the Jacobian by forward differences).
 *  `f(v, out)` gives the current into the block at each node (out zero on entry). `rel` is the difference step per volt:
 *  1e-6, or 1e-9 for a block whose currents turn over within microvolts (common.rs FdLim::fine, the ldo). */
export function fdStamp(c: Ctx, nodes: number[], v: number[], f: (v: number[], out: FdOut) => void, rel = 1e-6): void {
  // work arrays kept per block size, typed, and the context's fields read once: the same operations in the same order
  // (zero-filled arrays made or filled on every call, and the context read in the inner loop, cost 4x the block's own
  // currents)
  const n = nodes.length, w = fdWork[n] ?? (fdWork[n] = [new Float64Array(n), new Float64Array(n), new Float64Array(n)]);
  const i0 = w[0], i1 = w[1], jv = w[2], A = c.A, S = c.S, z = c.z;
  for (let r = 0; r < n; r++) { i0[r] = 0; jv[r] = 0; }
  f(v, i0);
  for (let col = 0; col < n; col++) {
    const cn = nodes[col];
    if (cn === 0) continue;
    const vc = v[col], d = rel * Math.max(Math.abs(vc), 1);
    v[col] = vc + d;
    for (let r = 0; r < n; r++) i1[r] = 0;
    f(v, i1); v[col] = vc;
    for (let r = 0; r < n; r++) {
      const j = (i1[r] - i0[r]) / d;
      if (j === 0) continue;
      const rn = nodes[r];
      if (rn > 0) { const q = (rn - 1) * S + cn - 1; A[q] += j; gw(A, q); }
      jv[r] += j * vc;
    }
  }
  for (let r = 0; r < n; r++) { const rn = nodes[r]; if (rn > 0) z[rn - 1] -= i0[r] - jv[r]; }
}
/** The node voltages a block is linearised at, into kept arrays (`lv` the part keeps for update(), `w` the copy fdStamp
 *  moves a node of): the arrays of the last call when the size is the same (stampNL of a block part on every Newton
 *  iteration made both, and the closure, anew). */
export function fdIter(c: Ctx, nodes: number[], lv: number[], w: number[]): [number[], number[]] {
  const n = nodes.length;
  if (lv.length !== n || w.length !== n) { lv = new Array<number>(n).fill(0.5); w = new Array<number>(n).fill(0.5); }
  for (let k = 0; k < n; k++) { const x = nv(c, nodes[k]); lv[k] = x; w[k] = x; }
  return [lv, w];
}
/** the currents a block's f writes (fdStamp's typed work array, or a plain array where accept() calls it) */
export type FdOut = number[] | Float64Array;
const fdWork: Float64Array[][] = [];
/** a node moved since the block was linearised there by more than the Rust engine's Newton tolerance (reltol 1e-3 of the
 *  larger value plus vntol 1 uV, engine.rs): this block has not converged yet */
export function fdMoved(c: Ctx, nodes: number[], v: number[]): number {
  let d = 0;
  for (let k = 0; k < nodes.length; k++) { const x = nv(c, nodes[k]); d = Math.max(d, Math.abs(x - v[k]) / (1e-6 + 1e-3 * Math.max(Math.abs(x), Math.abs(v[k])))); }
  return d > 1 ? d : 0;
}
class OpAmp extends Dev {
  spec: ParamSpec = {
    gain: { def: 1e5, gt: 0 }, gbw: { def: 1e6, gt: 0 }, slew: { def: 1e6, gt: 0 }, vos: { def: 0 }, rail: { def: 0, min: 0 }, iq: { def: 1e-3, min: 0 }, rout: { def: 50, gt: 0 },
    // datasheet extras (Rust ics.rs OpampX): drift, bias, rejection, swing to each rail, short-circuit current, input range,
    // the second pole (pm) and the input capacitance. The noise is not in this engine.
    vos_tc: { def: 0 }, temp: { def: 25 }, tnom: { def: 25 }, ib: { def: 0 }, ios: { def: 0 }, cmrr_db: { def: undefined }, psrr_db: { def: undefined }, vs_nom: { def: 5 },
    rail_hi: { def: undefined, min: 0 }, rail_lo: { def: undefined, min: 0 }, isc: { def: undefined, gt: 0 }, icmr_hi: { def: undefined }, icmr_lo: { def: undefined },
    pm: { def: undefined }, fp2: { def: undefined, gt: 0 }, fz2: { def: undefined }, cin: { def: undefined, min: 0 },
  };
  // ics.rs Opamp: a slew-limited transconductance ilim tanh(gain vd / ilim) into a dominant-pole node (1 ohm, gain / (2 pi gbw)
  // farad), an anti-windup soft clamp 0.2 V beyond the output range, a second pole node when pm is set, and the output
  // sclamp(pole, rail_lo, rail_hi) through rout (the supply current iq plus the load current from the rail that sources it).
  // One Newton stamp of the whole block by forward differences (FdBlock). (Before: a single-pole model whose slew and rail
  // limits switched the stamp to a fixed target, so the loop's slewing and saturation recovery were not the Rust engine's.)
  nl = true; iter = true;
  internalRails = true; sd = false; two = false; fp2 = 0; z2 = 0; cpole = 1; ilim = 1; x = false;
  cap = new JCapState(); cap2 = new JCapState(); cinP = new JCapState(); cinN = new JCapState();
  lv: number[] = [];
  setup() {
    const p = this.p, sp = this.part.p ?? {};
    const has = (k: string) => sp[k] !== undefined && sp[k] !== null && sp[k] !== '';
    this.internalRails = this.n.length < 5;
    this.sd = this.part.variant === 'sd' && this.n.length >= 6;
    this.cpole = p.gain / (2 * Math.PI * p.gbw);
    this.ilim = p.slew * this.cpole;
    const pm = has('pm') ? Number(p.pm) : 90;
    // ics.rs opamp_pole2: the second pole is fp2, else the one pm asks for; fz2 is the zero beside it
    const f2 = has('fp2') ? Number(p.fp2) : 0, fz = has('fz2') ? Number(p.fz2) : 0;
    this.two = f2 > 0 || (has('pm') && pm > 0 && pm < 89.9);
    this.fp2 = !this.two ? 0 : f2 > 0 ? f2 : p.gbw / Math.tan((90 - pm) * Math.PI / 180);
    this.z2 = this.two && fz !== 0 ? this.fp2 / fz : 0;
    this.x = ['ib', 'ios', 'cmrr_db', 'psrr_db', 'isc', 'icmr_hi', 'icmr_lo', 'en', 'inoise'].some(has);
    this.nInternal = this.two ? 2 : 1;
  }
  get ni() { return this.internal[0]; }
  get ni2() { return this.internal[1]; }
  cin() { return this.p.cin > 0 ? this.p.cin : 0; }
  vnegNode() { return this.internalRails ? 0 : this.n[4]; }
  /** the block's nodes (kept while the pins, the internal nodes and the variant are the same; callers only read it) */
  nodes(): number[] {
    const key = (this.internalRails ? 1 : 0) + (this.sd ? 2 : 0) + (this.two ? 4 : 0);
    if (this.ndOf === this.internal && this.ndPins === this.n && this.ndKey === key) return this.nd;
    const nd = this.internalRails ? this.n.slice(0, 3) : this.n.slice(0, 5);
    if (this.sd) nd.push(this.n[5]);
    nd.push(this.ni);
    if (this.two) nd.push(this.ni2);
    this.nd = nd; this.ndOf = this.internal; this.ndPins = this.n; this.ndKey = key;
    return nd;
  }
  private nd: number[] = []; private ndOf: number[] | null = null; private ndPins: number[] | null = null; private ndKey = -1;
  private lw: number[] = [];
  private fdF = (v: number[], o: FdOut) => this.currents(v, o);
  vos() { const p = this.p, sp = this.part.p ?? {}; return p.vos + (sp.vos_tc !== undefined ? p.vos_tc * 1e-6 * (p.temp - p.tnom) : 0); }
  /** ics.rs Opamp::currents: currents into [in+, in-, out, (v+, v-), (en), pole, (pole2)] at v */
  currents(v: number[], i: FdOut) {
    const p = this.p, sp = this.part.p ?? {};
    const [vp, vn, vo] = v;
    const [vpos, vneg] = this.internalRails ? [15, -15] : [v[3], v[4]];
    const k = this.two ? v.length - 2 : v.length - 1, vni = v[k];
    let vd = vp - vn + this.vos(), gate = 1;
    if (this.x) {
      if (p.cmrr_db != null) vd += (0.5 * (vp + vn) - 0.5 * (vpos + vneg)) * Math.pow(10, -p.cmrr_db / 20);
      if (p.psrr_db != null && !this.internalRails) vd += (vpos - vneg - p.vs_nom) * Math.pow(10, -p.psrr_db / 20);
      const vcm = 0.5 * (vp + vn);
      if (p.icmr_hi != null) gate *= sigmoid((vpos - p.icmr_hi - vcm) / 0.05);
      if (p.icmr_lo != null) gate *= sigmoid((vcm - vneg - p.icmr_lo) / 0.05);
    }
    const ilim = Math.max(this.ilim, 1.05 * Math.max(Math.abs(vpos), Math.abs(vneg)));
    let drive = ilim * Math.tanh(p.gain * vd / ilim);
    if (gate !== 1) drive *= gate;
    const rh = sp.rail_hi !== undefined ? p.rail_hi : p.rail, rl = sp.rail_lo !== undefined ? p.rail_lo : p.rail;
    const hi = vpos - rh, lo = vneg + rl;
    const s = 0.01, gcl = ilim / s;
    const over = s * softplus((vni - (hi + 0.2)) / s) - s * softplus(((lo - 0.2) - vni) / s);
    i[k] = vni - drive + gcl * over;
    const w = Math.min(Math.max(0.5 * 0.5 * (rh + rl), 1e-3), 0.02 * Math.max(Math.abs(hi - lo), 0.1));
    const vt = sclamp(!this.two ? vni : this.z2 === 0 ? v[k + 1] : this.z2 * vni + (1 - this.z2) * v[k + 1], lo, hi, w);
    let g = 1 / p.rout;
    if (this.sd) { g = g * sigmoid((v[5] - (vneg + 0.8)) / 0.05) + 1e-9; i[5] = 0; }
    let iout = g * (vo - vt);
    if (this.x && p.isc != null) { const r = iout / p.isc; iout /= Math.sqrt(Math.sqrt(1 + r * r * r * r)); }
    i[2] = iout; i[0] = 0; i[1] = 0;
    if (this.two) i[k + 1] = v[k + 1] - vni;
    let ibsum = 0;
    if (this.x) { const ibp = p.ib + 0.5 * p.ios, ibn = p.ib - 0.5 * p.ios; i[0] = ibp; i[1] = ibn; ibsum = ibp + ibn; }
    if (!this.internalRails) {
      const isrc = -iout, u = Math.max(0, Math.min(1, vpos - vneg - 0.5)), iq = p.iq * u * u * (3 - 2 * u), up = sourced(isrc, 1e-6);
      i[3] = iq + up; i[4] = -(iq + up - isrc);
      if (ibsum !== 0) i[4] -= ibsum;
    }
  }
  stampA(c: Ctx) {
    stG(c, this.ni, 0, this.cap.k(c) * this.cpole);
    if (this.two) stG(c, this.ni2, 0, this.cap2.k(c) / (2 * Math.PI * this.fp2));
    const ci = this.cin();
    if (ci > 0) { stG(c, this.n[0], this.vnegNode(), this.cinP.k(c) * ci); stG(c, this.n[1], this.vnegNode(), this.cinN.k(c) * ci); }
  }
  stampZ(c: Ctx) {
    stI(c, this.ni, 0, this.cap.hist(c, this.cpole * this.cap.v));
    if (this.two) { const c2 = 1 / (2 * Math.PI * this.fp2); stI(c, this.ni2, 0, this.cap2.hist(c, c2 * this.cap2.v)); }
    const ci = this.cin();
    if (ci > 0) { stI(c, this.n[0], this.vnegNode(), this.cinP.hist(c, ci * this.cinP.v)); stI(c, this.n[1], this.vnegNode(), this.cinN.hist(c, ci * this.cinN.v)); }
  }
  stampNL(c: Ctx) {
    const nd = this.nodes();
    [this.lv, this.lw] = fdIter(c, nd, this.lv, this.lw);
    fdStamp(c, nd, this.lw, this.fdF);
  }
  update(c: Ctx) { return fdMoved(c, this.nodes(), this.lv); }
  accept(c: Ctx) {
    const nd = this.nodes(), v = nd.map(k => nv(c, k)), i = new Array(nd.length).fill(0);
    this.currents(v, i);
    const vni = nv(c, this.ni);
    this.cap.accept(c, this.cpole * vni, this.cpole * this.cap.v, vni);
    if (this.two) { const c2 = 1 / (2 * Math.PI * this.fp2), v2 = nv(c, this.ni2); this.cap2.accept(c, c2 * v2, c2 * this.cap2.v, v2); }
    const pin = this.n.map(() => 0), np = this.internalRails ? 3 : 5;
    for (let k = 0; k < np; k++) pin[k] = i[k];
    const ci = this.cin();
    if (ci > 0) {
      const vneg = nv(c, this.vnegNode()), up = nv(c, this.n[0]) - vneg, un = nv(c, this.n[1]) - vneg;
      this.cinP.accept(c, ci * up, ci * this.cinP.v, up); this.cinN.accept(c, ci * un, ci * this.cinN.v, un);
      pin[0] += this.cinP.i; pin[1] += this.cinN.i;
      if (!this.internalRails) pin[4] -= this.cinP.i + this.cinN.i;
    }
    this.pinI = pin;
  }
  /** ics.rs Opamp: the pole capacitor (and the second pole's, and the input capacitors) are Cap2 states */
  lte(c: Ctx, o: LteRec) {
    this.cap.rec(c, o, this.cpole * nv(c, this.ni), this.cpole * this.cap.v);
    if (this.two) { const c2 = 1 / (2 * Math.PI * this.fp2); this.cap2.rec(c, o, c2 * nv(c, this.ni2), c2 * this.cap2.v); }
    const ci = this.cin();
    if (ci > 0) {
      const vneg = nv(c, this.vnegNode());
      this.cinP.rec(c, o, ci * (nv(c, this.n[0]) - vneg), ci * this.cinP.v); this.cinN.rec(c, o, ci * (nv(c, this.n[1]) - vneg), ci * this.cinN.v);
    }
  }
  save() { return [this.cap.v, this.cap.i, this.cap2.v, this.cap2.i, this.cinP.v, this.cinP.i, this.cinN.v, this.cinN.i]; }
  restore(s: any) { if (Array.isArray(s) && s.length >= 8) [this.cap.v, this.cap.i, this.cap2.v, this.cap2.i, this.cinP.v, this.cinP.i, this.cinN.v, this.cinN.i] = s; }
  nlDesc(c: Ctx) { return `in+ ${nv(c, this.n[0]).toFixed(3)} V, in− ${nv(c, this.n[1]).toFixed(3)} V, out ${nv(c, this.n[2]).toFixed(3)} V`; }
}
/** device.rs Edge: a digital output's smooth transition from `from` to `target` over `tr`, starting at `t0` (C1
 *  smoothstep); its start and end are breakpoints. */
export class Edge {
  from: number; target: number; t0 = -1; tr: number;
  clone(): Edge { return Object.assign(Object.create(Edge.prototype), this) as Edge; }
  constructor(v: number, tr: number) { this.from = v; this.target = v; this.tr = Math.max(tr, 1e-12); }
  value(t: number) {
    if (t <= this.t0) return this.from;
    if (t >= this.t0 + this.tr) return this.target;
    const u = Math.min(1, Math.max(0, (t - this.t0) / this.tr));
    return this.from + (this.target - this.from) * u * u * (3 - 2 * u);
  }
  /** a transition to v starting at t, continuous from the present value */
  go(t: number, v: number) { if (v === this.target) return; this.from = this.value(t); this.target = v; this.t0 = t; }
  nextBreakpoint(t: number) { return t < this.t0 - 1e-18 ? this.t0 : t < this.t0 + this.tr - 1e-18 ? this.t0 + this.tr : Infinity; }
  moving(t: number) { return t < this.t0 + this.tr; }
  /** a transition to v that begins `delay` after t (device.rs Edge::go_delayed) */
  goDelayed(t: number, delay: number, v: number) { if (v === this.target && !this.moving(t)) return; this.from = this.value(t); this.target = v; this.t0 = t + Math.max(0, delay); }
}
class Comparator extends Dev {
  spec: ParamSpec = {
    hyst: { def: 0, min: 0 }, tpd: { def: 1e-7, min: 0 }, tpd_f: { def: undefined, min: 0 }, opendrain: { def: 0 },
    // datasheet extras (ics.rs Comparator), the delay curve against overdrive (tpd_od, points of [V, s], log axes) read by tpdOd
    vos: { def: 0 }, vos_tc: { def: 0 }, temp: { def: 25 }, tnom: { def: 25 }, rout: { def: undefined, gt: 0 }, iq: { def: 1e-4, min: 0 }, ib: { def: 0 },
    voh_drop: { def: 0, min: 0 }, vol: { def: 0 },
  };
  high = false;
  // ics.rs Comparator: the output is rout to v- + (v+ - v-) s, s the output edge (0 low, 1 high, a smoothstep over tpd, the
  // fall over tpd_f, from the located crossing); an open drain sinks toward a target that falls with the edge (odSink). The current the
  // output sources comes from v+, the rest returns to v- (one Newton stamp, FdBlock). (D12: the low level was 0 V and
  // rout 50 ohm.)
  nl = true; iter = true;
  rout = 10;
  edge = new Edge(0, 1e-7);
  lv: number[] = [];
  /** the edge value the block is solved with (at the step's time) */
  sNow = 0;
  setup() {
    this.rout = this.p.rout != null ? Math.max(1e-3, this.p.rout) : 10; this.edge.tr = Math.max(1e-10, this.high || this.p.tpd_f == null ? this.p.tpd : this.p.tpd_f);
    const raw = this.part.p?.tpd_od;
    // curve.rs points + read_axes: numbers only, sorted by x, a repeated x keeps the last, then x and y above 0 (log axes)
    const all = (Array.isArray(raw) ? raw : []).filter((q: any) => Array.isArray(q) && q.length >= 2 && typeof q[0] === 'number' && typeof q[1] === 'number' && isFinite(q[0]) && isFinite(q[1])).map((q: any) => [q[0], q[1]] as [number, number]);
    all.sort((a, b) => a[0] - b[0]);
    const pts: [number, number][] = [];
    for (const q of all) { if (pts.length && pts[pts.length - 1][0] === q[0]) pts[pts.length - 1] = q; else pts.push(q); }
    const ok = pts.filter(q => q[0] > 0 && q[1] > 0);
    this.od = ok.length ? ok : null;
  }
  nextBreakpoint(t: number) { const e = this.edge.nextBreakpoint(t), f = this.fireAt(); return f !== null && f > t ? Math.min(e, f) : e; }
  /** ics.rs Comparator::currents: into [in+, in-, out, v+, v-] at v with edge value s */
  currents(s: number, v: number[], i: FdOut) {
    const [, , vo, vpos, vneg] = v, rout = this.rout;
    const u = Math.max(0, Math.min(1, vpos - vneg - 0.5)), on = u * u * (3 - 2 * u), dh = this.p.voh_drop, vol = this.p.vol * on;
    // levels off the rails (voh_drop, vol): the high level never falls below the low one, the low level needs a supply
    const vt = dh || this.p.vol ? vneg + vol + smax2(vpos - vneg - dh - vol, 0, 0.05) * s : vneg + (vpos - vneg) * s;
    const iout = this.p.opendrain ? odSink(vo, vpos, vneg, s, rout) : (vo - vt) / rout;
    i[0] = 0; i[1] = 0; i[2] = iout;
    const isrc = -iout, iq = this.p.iq * on, up = sourced(isrc, 1e-6);
    i[3] = iq + up; i[4] = -(iq + up - isrc);
    if (this.p.ib) { i[0] = this.p.ib; i[1] = this.p.ib; i[4] -= 2 * this.p.ib; }
  }
  stampNL(c: Ctx) {
    this.sNow = this.edge.value(c.t);
    [this.lv, this.lw] = fdIter(c, this.n, this.lv, this.lw);
    fdStamp(c, this.n, this.lw, this.fdF);
  }
  private lw: number[] = [];
  private fdF = (v: number[], o: FdOut) => this.currents(this.sNow, v, o);
  update(c: Ctx) { return fdMoved(c, this.n, this.lv); }
  /** ics.rs Comparator::want */
  want(c: Ctx) {
    const sp = this.part.p ?? {};
    const vd = nv(c, this.n[0]) - nv(c, this.n[1]) + this.p.vos + (sp.vos_tc !== undefined ? this.p.vos_tc * 1e-6 * (this.p.temp - this.p.tnom) : 0), h = this.p.hyst / 2;
    return this.high ? vd > -h : vd > h;
  }
  /** ics.rs Comparator::pend: a crossing whose tpd_od delay runs [time of the crossing, the state it leads to, the largest
   *  overdrive since] */
  pend: [number, boolean, number] | null = null;
  /** the tpd_od curve (Curve::read_axes log-log: points with x and y above 0, in order), null without one */
  od: [number, number][] | null = null;
  /** ics.rs Comparator::overdrive towards state w */
  overdrive(c: Ctx, w: boolean) {
    const sp = this.part.p ?? {};
    const vd = nv(c, this.n[0]) - nv(c, this.n[1]) + this.p.vos + (sp.vos_tc !== undefined ? this.p.vos_tc * 1e-6 * (this.p.temp - this.p.tnom) : 0), h = this.p.hyst / 2;
    return w ? vd - h : -h - vd;
  }
  /** curve.rs Curve::at on log axes, the ends held */
  odAt(x: number) {
    const p = this.od!, n = p.length;
    if (x <= p[0][0]) return p[0][1];
    if (x >= p[n - 1][0]) return p[n - 1][1];
    let k = 1; while (p[k][0] < x) k++;
    const [x0, y0] = p[k - 1], [x1, y1] = p[k], t = Math.log(x / x0) / Math.log(x1 / x0);
    return Math.exp(Math.log(y0) + t * (Math.log(y1) - Math.log(y0)));
  }
  fireAt(): number | null { return this.pend && this.od ? this.pend[0] + this.odAt(Math.max(this.pend[2], 1e-6)) : null; }
  event(c: Ctx) { const w = this.want(c); return this.pend ? w !== this.pend[1] : w !== this.high; }
  accept(c: Ctx) { this.take(c, false); }
  dcAccept(c: Ctx) { this.take(c, true); }
  take(c: Ctx, dc: boolean) {
    const nh = this.want(c);
    const i = [0, 0, 0, 0, 0];
    this.currents(this.edge.value(c.t), this.n.map(k => nv(c, k)), i);
    this.pinI = i;
    const tr = (w: boolean) => Math.max(1e-10, w || this.p.tpd_f == null ? this.p.tpd : this.p.tpd_f);
    if (dc || !this.od) {
      this.pend = null;
      if (nh !== this.high) {
        this.high = nh; this.changed = true;
        if (dc) this.edge = new Edge(+nh, this.edge.tr);
        else { this.edge.go(c.t, +nh); this.edge.tr = tr(nh); }
      }
      return;
    }
    // tpd_od: the delay runs from the crossing, read at the largest overdrive since; an input that goes back cancels it
    if (this.pend && nh === this.pend[1]) this.pend = [this.pend[0], this.pend[1], Math.max(this.pend[2], this.overdrive(c, this.pend[1]))];
    else if (this.pend) this.pend = null;
    else if (nh !== this.high) this.pend = [c.t, nh, this.overdrive(c, nh)];
    const f = this.fireAt();
    if (this.pend && f !== null && c.t >= f - 1e-15 * Math.max(Math.abs(f), 1)) {
      const w = this.pend[1];
      this.pend = null; this.high = w; this.changed = true;
      this.edge.go(c.t, +w); this.edge.tr = tr(w);
    }
  }
  save() { return this.pend ? [this.high, ...this.pend] : this.high; }
  restore(s: any) { const a = Array.isArray(s); this.high = !!(a ? s[0] : s); this.edge = new Edge(+this.high, this.edge.tr); this.pend = a ? [s[1], s[2], s[3]] : null; }
  snap() { return [this.save(), this.edge.clone()]; }
  unsnap(s: any) { this.restore(s[0]); this.edge = s[1].clone(); }
}
class Timer555 extends Dev {
  // datasheet values (ics.rs Timer555): divider rdiv each, the output high vcc - voh_drop (smooth at 0), low vol, rout,
  // the discharge rdis, the supply current iq (faded in from 1.2 to 2.2 V of supply), the output edge tpd, the reset level
  // and the threshold / trigger fractions of the control voltage, the threshold and trigger pin currents
  spec: ParamSpec = {
    rdiv: { def: 5000, gt: 0 }, voh_drop: { def: 1.7, min: 0 }, vol: { def: 0.1 }, rout: { def: 10, gt: 0 }, rdis: { def: 10, gt: 0 },
    vreset: { def: 0.7 }, kthr: { def: 1, gt: 0 }, ktrig: { def: 0.5, gt: 0 }, iq: { def: 3e-3, min: 0 }, tpd: { def: 1e-7, min: 0 }, ithr: { def: 0 }, itrig: { def: 0 },
  };
  q = false;
  /** ics.rs Timer555: the output and the discharge follow the edge s (a smoothstep over tpd after the located crossing):
   *  the output is lo + (hi - lo) s through rout (the current it sources from vcc), the discharge (1 - s) / rdis + 1 nS.
   *  One Newton stamp of [gnd, out, dis, vcc] (FdBlock); the divider is linear. */
  nl = true; iter = true;
  edge = new Edge(0, 1e-7);
  lv: number[] = [];
  setup() { this.edge.tr = Math.max(1e-12, this.p.tpd); }
  nextBreakpoint(t: number) { return this.edge.nextBreakpoint(t); }
  /** the block's nodes [gnd, out, dis, vcc] (kept while the pins are the same; callers only read it) */
  fdNodes() { if (this.ndPins !== this.n) { this.nd = [this.n[0], this.n[2], this.n[6], this.n[7]]; this.ndPins = this.n; } return this.nd; }
  private nd: number[] = []; private ndPins: number[] | null = null;
  private lw: number[] = []; private sNow = 0;
  private fdF = (v: number[], o: FdOut) => this.currents(this.sNow, v, o);
  /** currents into [gnd, out, dis, vcc] at v with edge value s (ics.rs Timer555::currents) */
  currents(s: number, v: number[], i: FdOut) {
    const [vg, vo, vd, vcc] = v, p = this.p;
    const hi = vg + smax2(vcc - vg - p.voh_drop, 0, 0.05), lo = vg + p.vol, vt = lo + (hi - lo) * s;
    const iout = (vo - vt) / p.rout, gdis = (1 - s) / p.rdis + 1e-9, idis = gdis * (vd - vg);
    const u = Math.max(0, Math.min(1, vcc - vg - 1.2)), iq = p.iq * u * u * (3 - 2 * u), isrc = -iout;
    i[1] = iout; i[2] = idis; i[3] = iq + sourced(isrc, 1e-6); i[0] = -(i[1] + i[2] + i[3]);
  }
  // pins: gnd, trig, out, reset, ctrl, thr, dis, vcc; the divider vcc - ctrl rdiv, ctrl - gnd 2 rdiv (ctrl - mid - gnd)
  stampA(c: Ctx) {
    const [gnd, , , , ctrl, , , vcc] = this.n;
    stG(c, vcc, ctrl, 1 / this.p.rdiv); stG(c, ctrl, gnd, 1 / (2 * this.p.rdiv));
  }
  stampZ(c: Ctx) {
    const [gnd, trig, , , , thr] = this.n;
    if (this.p.ithr) stI(c, thr, gnd, this.p.ithr);
    if (this.p.itrig) stI(c, trig, gnd, this.p.itrig);
  }
  stampNL(c: Ctx) {
    this.sNow = this.edge.value(c.t);
    const nd = this.fdNodes();
    [this.lv, this.lw] = fdIter(c, nd, this.lv, this.lw);
    fdStamp(c, nd, this.lw, this.fdF);
  }
  update(c: Ctx) { return fdMoved(c, this.fdNodes(), this.lv); }
  /** ics.rs Timer555::want: reset first, then the trigger, then the threshold */
  want(c: Ctx) {
    const [gnd, trig, , reset, ctrl, thr] = this.n;
    const vg = nv(c, gnd), vc = nv(c, ctrl) - vg;
    if (nv(c, reset) - vg < this.p.vreset) return false;
    if (nv(c, trig) - vg < this.p.ktrig * vc) return true;
    if (nv(c, thr) - vg > this.p.kthr * vc) return false;
    return this.q;
  }
  event(c: Ctx) { return this.want(c) !== this.q; }
  accept(c: Ctx) { this.take(c, false); }
  dcAccept(c: Ctx) { this.take(c, true); }
  take(c: Ctx, dc: boolean) {
    const [gnd, trig, , , ctrl, thr, , vcc] = this.n;
    const i = [0, 0, 0, 0];
    this.currents(this.edge.value(c.t), this.fdNodes().map(k => nv(c, k)), i);
    const vg = nv(c, gnd), g = 1 / this.p.rdiv;
    const i1 = (nv(c, vcc) - nv(c, ctrl)) * g, i3 = (nv(c, ctrl) - vg) * g / 2;
    const pin = [i[0] - i3, 0, i[1], 0, -i1 + i3, 0, i[2], i[3] + i1];
    if (this.p.ithr || this.p.itrig) { pin[5] += this.p.ithr; pin[1] += this.p.itrig; pin[0] -= this.p.ithr + this.p.itrig; }
    void trig; void thr;
    this.pinI = pin;
    const q = this.want(c);
    if (q !== this.q) {
      this.q = q; this.changed = true;
      if (dc) this.edge = new Edge(+q, this.edge.tr); else this.edge.go(c.t, +q);
    }
  }
  save() { return this.q; }
  restore(s: any) { this.q = !!s; this.edge = new Edge(+this.q, this.edge.tr); }
  snap() { return [this.save(), this.edge.clone()]; }
  unsnap(s: any) { this.restore(s[0]); this.edge = s[1].clone(); }
  extra() { return { q: this.q ? 1 : 0 }; }
}

/* ------------------------------------------------------------ power blocks */
/** Smooth min / max of a and b with corner width w, and the smooth positive part (bs-engine num.rs smin, smax, pos). */
export const smin2 = (a: number, b: number, w: number) => 0.5 * (a + b - Math.sqrt((a - b) * (a - b) + w * w));
export const smax2 = (a: number, b: number, w: number) => 0.5 * (a + b + Math.sqrt((a - b) * (a - b) + w * w));
export const posW = (x: number, w: number) => (x <= 0 ? 0 : x < w ? x * x / (2 * w) : x - 0.5 * w);
/** num.rs sourced: 0 for x <= 0 and exactly x from w on. The current an output sources comes out of the supply pin, all of it. */
export const sourced = (x: number, w: number) => (x <= 0 ? 0 : x < w ? x * (x / w) * (2 - x / w) : x);
class Reg extends Dev {
  spec: ParamSpec = {
    kind: { def: 'ldo', str: true }, vset: { def: 5 }, vdo: { def: 0.3, min: 0 }, rout: { def: 0.05, gt: 0 }, iq: { def: 1e-3, min: 0 },
    ilim: { def: 1, gt: 0 }, psrr_db: { def: 60 }, noise_vrms: { def: 0, min: 0 }, eff: { def: 0.9, gt: 0, max: 1 }, fsw: { def: 5e5, gt: 0 },
    ripple: { def: 0.02, min: 0 }, tau: { def: 2e-5, gt: 0 }, uvlo: { def: 1 }, mult: { def: undefined },
    // PSRR corner: the input-ripple average (1 ms, 159.15 Hz, unless the part sets it); below it the rejection improves 20 dB/dec
    psrr_fc: { def: undefined, gt: 0 },
    // datasheet extras (ics.rs Reg): line regulation, tempco, soft start, foldback. The output-capacitor loop (fu) and the
    // noise are not in this engine.
    lnr: { def: 0 }, vin_nom: { def: undefined }, tc: { def: 0 }, tc2: { def: 0 }, temp: { def: 25 }, tnom: { def: 25 },
    tss: { def: 0, min: 0 }, ifold: { def: undefined, min: 0 },
    // the isolated form (kind iso, 4 pins in, out, gnd, gnd2): the barrier between the two grounds
    r_iso: { def: 1e9, gt: 0 }, c_iso: { def: 1e-11, min: 0 },
  };
  // ics.rs Reg: the target (vset, held below vin - vdo in dropout, times the supply factor of uvlo) drives an internal lag
  // node (1 S to the target, tau farad to the output return: a first-order response tau, every kind); the output is
  // (lag + ripple / psrr terms - vout) / rout through the smooth current limit x / (1 + (x / ilim)^4)^(1/4). The whole block
  // is a Newton stamp by forward differences (FdBlock). The lag node keeps the output from following a target that jumps
  // with the input in dropout within one Newton iteration (the heat-dropper halted with E_NEWTON at the load switch-on).
  iter = true; nl = true;
  nInternal = 1;
  kind = 'ldo';
  /** the lag node's capacitor (tau F to the output return) */
  lag = new JCapState();
  /** barrier capacitor voltage gnd - gnd2 at the last accepted step (4-pin form) */
  vbar = 0;
  /** the output return: gnd2 on the 4-pin isolated form, else gnd (the output, its target and current are referenced to it) */
  get og() { return this.n.length > 3 ? this.n[3] : this.n[2]; }
  get nt() { return this.internal[0]; }
  /** the block's nodes: in, out, gnd, lag (, gnd2) */
  nodes() { return this.n.length > 3 ? [this.n[0], this.n[1], this.n[2], this.nt, this.n[3]] : [this.n[0], this.n[1], this.n[2], this.nt]; }
  bar(c: Ctx) { return 1 / this.p.r_iso + this.bc.k(c) * this.p.c_iso; }
  /** the barrier capacitor (ics.rs bar_c, a Cap2 integrated by the engine's rule: it was backward Euler here) */
  bc = new JCapState();
  T = 0; Tl = 0;     // lag node voltage the last linearisation saw (this iteration / last iteration)
  vinLp = NaN;       // low-passed input for PSRR (ics.rs vin_lp)
  tauPsrr = 1e-3;    // time constant of that average (ics.rs tau_psrr)
  tOn = -Infinity; wasOn = false;
  iout = 0; iin = 0; iinN = 0;
  setup() { this.kind = regKind(this.part); this.tauPsrr = 1 / (2 * Math.PI * (this.p.psrr_fc ?? 1 / (2 * Math.PI * 1e-3))); }
  vin(c: Ctx) { return nv(c, this.n[0]) - nv(c, this.n[2]); }
  /** supply factor 0..1 (exactly 0 below uvlo - 0.5 V): num.rs powered(vin, uvlo, 0.5) */
  pw(vin: number) { const u = Math.max(0, Math.min(1, (vin - (Math.max(0.5, this.p.uvlo) - 0.5)) / 0.5)); return u * u * (3 - 2 * u); }
  /** ics.rs Reg::target */
  target(vin: number): number {
    const p = this.p, w = 0.02, on = this.pw(vin);
    const vs0 = p.vset * tempFactor(p);
    const vset = p.lnr ? vs0 + p.lnr * 1e-3 * (vin - (p.vin_nom ?? p.vset + p.vdo + 1)) : vs0;
    const mult = p.mult ?? (this.part.p?.kind === 'doubler' || (!this.part.p?.kind && this.part.variant === 'doubler') ? 2 : -1);
    switch (this.kind) {
      case 'buck': return smax2(smin2(vset, 0.95 * vin, w), 0, w) * on;
      case 'boost': return smax2(vset, vin - 0.4, w) * on + Math.max(0, vin - 0.4) * (1 - on);
      case 'buckboost': case 'iso': return vset * on;
      case 'chargepump': case 'inverter': case 'doubler': return mult * vin * on;
      case 'ref': return this.part.p?.vdo !== undefined ? smax2(smin2(vset, vin - p.vdo, w), 0, w) * on : vset * on;
      default: return smax2(smin2(vset, vin - p.vdo, w), 0, w) * on;
    }
  }
  switcher() { return this.kind === 'buck' || this.kind === 'boost' || this.kind === 'buckboost' || this.kind === 'iso'; }
  ldo() { return !this.switcher() && this.kind !== 'ref' && this.kind !== 'chargepump' && this.kind !== 'inverter' && this.kind !== 'doubler'; }
  /** PSRR: always on kind ldo; on kind ref only when the part sets psrr_db (ics.rs Reg::psrr_on) */
  psrrOn() { const v = this.part.p?.psrr_db; return this.kind === 'ldo' || (this.kind === 'ref' && v !== undefined && v !== null && v !== ''); }
  /** ics.rs Reg::currents: currents into [in, out, gnd, lag (, gnd2)] at node voltages v; returns the lag target used */
  currents(c: Ctx, v: number[], out: number[]): number {
    const p = this.p, iso = v.length > 4, og = iso ? 4 : 2;
    const vin = v[0] - v[2], vr = v[og], vout = v[1] - vr, on = this.pw(vin);
    const T = this.target(vin);
    // a DC solve is the steady state: the soft start fully up (ics.rs Reg::currents)
    out[3] = p.tss > 0 && !c.dc ? (v[3] - vr) - T * Math.max(0, Math.min(1, (c.t - this.tOn) / p.tss)) : (v[3] - vr) - T;
    let tgt = v[3] - vr;
    if (this.switcher() && p.ripple > 0 && (c.ms ?? c.dt) <= 0.1 / p.fsw) {
      const q = c.t * p.fsw, ph = q - Math.floor(q);
      tgt += p.ripple * (2 * Math.abs(2 * ph - 1) - 1) * on;
    }
    if (this.psrrOn() && !c.dc && Number.isFinite(this.vinLp)) tgt += Math.pow(10, -p.psrr_db / 20) * (vin - this.vinLp) * on;
    const x = (tgt - vout) / p.rout;
    const ilim = p.ifold != null ? p.ifold + (p.ilim - p.ifold) * Math.max(0, Math.min(1, vout / p.vset)) : p.ilim;
    const r = x / ilim;
    let xs = x / Math.sqrt(Math.sqrt(1 + r * r * r * r));
    // an unpowered block cannot sink: the output goes high impedance
    const src = sourced(xs, 1e-6);
    xs = src + (xs - src) * on + 1e-9 * (tgt - vout);
    const iin = this.kind === 'ldo' || this.kind === 'ref' || !(this.switcher() || this.kind === 'chargepump' || this.kind === 'inverter' || this.kind === 'doubler')
      ? sourced(xs, 1e-6) + p.iq * on
      : sourced(vout * xs, 1e-6) / (p.eff * smax2(Math.abs(vin), 0.5, 0.05)) * on + p.iq * on;
    out[0] = iin; out[1] = -xs;
    if (!iso) out[2] = -iin + xs - out[3];
    else { out[2] = -iin; out[og] = xs - out[3]; }
    return tgt;
  }
  stampA(c: Ctx) {
    if (this.n.length > 3) stG(c, this.n[2], this.n[3], this.bar(c));
    stG(c, this.nt, this.og, this.lag.k(c) * this.p.tau);
  }
  /** the input and output voltages the block was last linearised at, each moved at most 1 V per Newton iteration and
   *  bracketed (bs-engine FdLim, dv0 1 V): an iterate Newton leaves upwards is a lower bound, one it leaves downwards an
   *  upper bound (and so is one where Newton turns back), and once both exist the midpoint is taken. In current limit the output current is flat, and Newton's
   *  jump from a flat region bounced between the source and the sink limit forever (0 V -> +16.7 V -> -16.7 V ...) */
  lin = [{ last: NaN, lo: -Infinity, hi: Infinity, step: 0 }, { last: NaN, lo: -Infinity, hi: Infinity, step: 0 }];
  kt = NaN; kdt = NaN;
  limit(k: number, d: number): number {
    const L = this.lin[k];
    let dl = d;
    if (Number.isFinite(L.last)) {
      // also a step that turns back (Newton cycling between the source and the sink limit with steps under 1 V)
      const step = d - L.last, inside = d > L.lo && d < L.hi, back = step * L.step < 0 && Math.abs(step) > 1e-3;
      L.step = step;
      if (Math.abs(step) > 1 || !inside || back) {
        if (step > 0) L.lo = Math.max(L.lo, L.last); else L.hi = Math.min(L.hi, L.last);
        dl = Number.isFinite(L.lo) && Number.isFinite(L.hi) ? 0.5 * (L.lo + L.hi) : Math.abs(step) > 1 ? L.last + Math.sign(step) : d;
        if (L.hi - L.lo < 1e-9) { L.lo = -Infinity; L.hi = Infinity; }
      } else { L.lo = -Infinity; L.hi = Infinity; }
    }
    L.last = dl;
    return dl;
  }
  stampNL(c: Ctx) {
    const nodes = this.nodes(), n = nodes.length, v = nodes.map(k => nv(c, k)), f0 = new Array(n).fill(0), f1 = new Array(n).fill(0);
    const og = n > 4 ? 4 : 2;
    // a new step or a new try of one (FdLim: cx.init) starts without a bracket
    if (c.t !== this.kt || c.dt !== this.kdt) { this.kt = c.t; this.kdt = c.dt; for (const L of this.lin) { L.lo = -Infinity; L.hi = Infinity; L.step = 0; } }
    v[0] = v[2] + this.limit(0, v[0] - v[2]);
    v[1] = v[og] + this.limit(1, v[1] - v[og]);
    this.T = this.currents(c, v, f0);
    this.iinN = f0[0];
    // the Jacobian by forward differences at the limited voltages
    const J: number[][] = f0.map(() => new Array(n).fill(0));
    for (let col = 0; col < n; col++) {
      if (nodes[col] === 0) continue;
      const d = 1e-6 * Math.max(1, Math.abs(v[col])), vv = v.slice(); vv[col] += d;
      f1.fill(0);
      this.currents(c, vv, f1);
      for (let rr = 0; rr < n; rr++) J[rr][col] = (f1[rr] - f0[rr]) / d;
    }
    for (let rr = 0; rr < n; rr++) {
      const row = nodes[rr]; if (row === 0) continue;
      let jv = 0;
      for (let col = 0; col < n; col++) { const cn = nodes[col]; if (cn === 0) continue; const A = c.A, q = (row - 1) * c.S + cn - 1; A[q] += J[rr][col]; gw(A, q); jv += J[rr][col] * v[col]; }
      // current into the part at row: f0 + J (v - v0) -> the row's right side gets -(f0 - J v0)
      c.z[row - 1] -= f0[rr] - jv;
    }
  }
  stampZ(c: Ctx) {
    const p = this.p;
    if (this.n.length > 3 && p.c_iso > 0) stI(c, this.n[2], this.n[3], this.bc.hist(c, p.c_iso * this.bc.v));
    stI(c, this.nt, this.og, this.lag.hist(c, p.tau * this.lag.v));
  }
  update(c: Ctx) {
    const vo = nv(c, this.n[1]) - nv(c, this.og);
    const vi = this.vin(c), lag = (Number.isFinite(this.lin[0].last) ? Math.abs(vi - this.lin[0].last) : 0) + (Number.isFinite(this.lin[1].last) ? Math.abs(vo - this.lin[1].last) : 0);
    const d = Math.abs(this.T - this.Tl) + Math.abs(this.iinN - this.iin) * this.p.rout + lag;
    this.Tl = this.T; this.iin = this.iinN;
    return d > 1e-6 ? d : 0;
  }
  accept(c: Ctx) {
    const nodes = this.nodes(), v = nodes.map(k => nv(c, k)), f = new Array(nodes.length).fill(0);
    const vin = this.vin(c), vt = nv(c, this.nt) - nv(c, this.og);
    this.lin = [{ last: vin, lo: -Infinity, hi: Infinity, step: 0 }, { last: nv(c, this.n[1]) - nv(c, this.og), lo: -Infinity, hi: Infinity, step: 0 }];
    // the currents at the accepted point with the input low-pass the solve used
    this.currents(c, v, f);
    this.iin = f[0]; this.iinN = f[0]; this.iout = -f[1];
    this.lag.accept(c, this.p.tau * vt, this.p.tau * this.lag.v, vt);
    if (this.p.tss > 0) {
      // a soft start counts from the moment the input brings the block on and starts again at every power-up; while the
      // input is down the target is 0 (ics.rs Reg::accept)
      const up = this.pw(vin) >= 0.5;
      if (c.dc) this.tOn = up ? -Infinity : Infinity; else if (up && !this.wasOn) this.tOn = c.t; else if (!up) this.tOn = Infinity;
      this.wasOn = up;
    }
    if (c.dc || !Number.isFinite(this.vinLp)) this.vinLp = vin;
    else this.vinLp += (vin - this.vinLp) * Math.min(1, c.dt / this.tauPsrr);
    if (this.n.length > 3) {
      // isolated: the input current returns through gnd, the output current through gnd2, the barrier current flows gnd to gnd2
      const vb = nv(c, this.n[2]) - nv(c, this.n[3]), ci = this.p.c_iso;
      this.bc.accept(c, ci * vb, ci * this.bc.v, vb);
      const ib = vb / this.p.r_iso + (ci > 0 ? this.bc.i : 0);
      this.vbar = vb;
      this.pinI = [this.iin, -this.iout, ib - this.iin, this.iout - ib];
    } else this.pinI = [this.iin, -this.iout, this.iout - this.iin];
  }
  lte(c: Ctx, o: LteRec) {
    const vt = nv(c, this.nt) - nv(c, this.og);
    this.lag.rec(c, o, this.p.tau * vt, this.p.tau * this.lag.v);
    if (this.n.length > 3 && this.p.c_iso > 0) { const vb = nv(c, this.n[2]) - nv(c, this.n[3]); this.bc.rec(c, o, this.p.c_iso * vb, this.p.c_iso * this.bc.v); }
  }
  save() { return { T: this.T, lv: this.lag.v, li: this.lag.i, vinLp: this.vinLp, iin: this.iin, vbar: this.vbar, bi: this.bc.i, tOn: this.tOn, wasOn: this.wasOn }; }
  restore(s: any) {
    if (!s) return;
    this.T = s.T ?? 0; this.Tl = this.T; this.vinLp = s.vinLp ?? NaN; this.iin = s.iin ?? 0; this.vbar = s.vbar ?? 0; this.bc.v = this.vbar; this.bc.i = s.bi ?? 0;
    if (s.lv !== undefined) { this.lag.v = s.lv; this.lag.i = s.li ?? 0; }
    if (s.tOn !== undefined) { this.tOn = s.tOn; this.wasOn = !!s.wasOn; }
  }
  extra() {
    const vout = this.lag.v - this.iout * this.p.rout;
    return { target: this.lag.v, out: vout, iout: this.iout, iin: this.iin };
  }
}

/* ------------------------------------------------------------ mixed signal */
class PwmGen extends Dev {
  spec: ParamSpec = { freq: { def: 1e5, gt: 0 }, vramp_lo: { def: 0 }, vramp_hi: { def: 1 }, vhi: { def: 5 }, rout: { def: 10, gt: 0 }, tr: { def: 1e-8, min: 0 } };
  high = false;
  duty = 0;
  // pins: ctrl, out, gnd. Output: Norton (vhi or 0) through rout. mixed.rs PwmGen: the output goes high at the start of
  // each period (a breakpoint) when the duty is above 0, and low where the sawtooth phase reaches the duty (an event, located).
  edge = new Edge(0, 1e-8);
  setup() { this.edge.tr = Math.max(1e-12, this.p.tr); }
  stampA(c: Ctx) { stG(c, this.n[1], this.n[2], 1 / this.p.rout); }
  stampZ(c: Ctx) { const s = this.edge.value(c.t); if (s) stI(c, this.n[2], this.n[1], this.p.vhi * s / this.p.rout); }
  dutyOf(c: Ctx) {
    const p = this.p, span = p.vramp_hi - p.vramp_lo, v = nv(c, this.n[0]) - nv(c, this.n[2]);
    if (Math.abs(span) < 1e-12) return v > p.vramp_lo ? 1 : 0;
    return Math.max(0, Math.min(1, (v - p.vramp_lo) / span));
  }
  phase(t: number) { const q = t * this.p.freq, f = q - Math.floor(q); return f > 1 - 1e-9 ? 0 : f; }
  event(c: Ctx) { const ph = this.phase(c.t); return this.high && ph >= this.dutyOf(c) && ph > 1e-9; }
  nextBreakpoint(t: number) { const f = this.p.freq; let nb = (Math.floor(t * f) + 1) / f; if (nb <= t) nb += 1 / f; return Math.min(nb, this.edge.nextBreakpoint(t)); }
  accept(c: Ctx) { this.take(c, false); }
  dcAccept(c: Ctx) { this.take(c, true); }
  take(c: Ctx, dc: boolean) {
    const p = this.p;
    this.duty = this.dutyOf(c);
    const vo = nv(c, this.n[1]) - nv(c, this.n[2]);
    const iout = (p.vhi * this.edge.value(c.t) - vo) / p.rout;
    this.pinI = [0, -iout, iout];
    const ph = this.phase(c.t);
    const want = ph < 1e-9 ? this.duty > 1e-9 : this.high && ph < this.duty;
    if (want !== this.high) {
      this.high = want; this.changed = true;
      if (dc) this.edge = new Edge(+want, this.edge.tr); else this.edge.go(c.t, +want);
    }
  }
  save() { return this.high; }
  restore(s: any) { this.high = !!s; this.edge = new Edge(+this.high, this.edge.tr); }
  snap() { return [this.save(), this.edge.clone()]; }
  unsnap(s: any) { this.restore(s[0]); this.edge = s[1].clone(); }
  extra() { return { duty: this.duty, out_duty: this.duty }; }
}

/* ------------------------------------------------------------ programmable controller (Rhai subset) */
type OutCh = { mode: 'off' | 'pwm' | 'dout' | 'dac'; freq: number; duty: number; v: number; inv?: number };
class Ctrl extends Dev {
  spec: ParamSpec = {
    inputs: { def: 2, min: 0, max: 16 }, outputs: { def: 2, min: 0, max: 16 }, fs: { def: 1e5, gt: 0 }, bits: { def: 12, min: 1, max: 24 },
    vref: { def: 3.3, gt: 0 }, vhi: { def: 3.3 }, rout: { def: 50, gt: 0 }, tr: { def: 1e-8, min: 0 }, code: { def: '', str: true },
  };
  N = 2; M = 2;
  script: Script | null = null;
  state: Record<string, any> = {};
  outs: OutCh[] = [];
  nextSample = 0;
  lastCode: string | null = null;
  started = false;
  logs = 0;
  setup() {
    this.N = Math.round(this.p.inputs); this.M = Math.round(this.p.outputs);
    while (this.outs.length < this.M) this.outs.push({ mode: 'off', freq: 0, duty: 0, v: 0 });
    this.outs.length = this.M;
    // ctrl.rs OutCh: every output follows an Edge of rise time tr (smoothstep) to its new level, from where it is
    while (this.edges.length < this.M) this.edges.push(new Edge(0, Math.max(this.p.tr, 1e-12)));
    this.edges.length = this.M;
    for (const e of this.edges) e.tr = Math.max(this.p.tr, 1e-12);
    const code = String(this.p.code || '');
    if (code === this.lastCode) return;
    this.lastCode = code;
    this.loadDiags = [];
    this.script = null; this.started = false; this.state = {}; this.nextSample = 0;
    try {
      this.script = new Script(code, { builtins: this.builtins(), budget: 100000 });
      if (!this.script.has('step')) this.loadDiags.push({ code: 'E_SCRIPT', message: `${this.id}: the code has no fn step(s, t, ain).`, fix: 'Add fn step(s, t, ain) { ... } that sets the outputs.' });
    } catch (e) {
      const se = e as ScriptError;
      this.loadDiags.push({ code: 'E_SCRIPT', message: `${this.id} line ${se.line} col ${se.col}: ${se.message}`, fix: `Fix the code of ${this.id} in the inspector (Code tab).` });
    }
  }
  builtins(): Record<string, (...a: any[]) => any> {
    const ch = (k: any) => {
      const i = Math.round(Number(k));
      if (!(i >= 0 && i < this.M)) throw new Error(`output channel ${k} does not exist (outputs = ${this.M})`);
      return this.outs[i];
    };
    const num = (x: any) => { if (typeof x !== 'number') throw new Error(`expected a number, got ${typeof x === 'boolean' ? 'bool' : typeof x}`); return x; };
    const unsupported = (name: string) => () => { throw new Error(`'${name}' is not supported by the JS live engine. It runs on the WASM engine`); };
    const say = (m: any) => { if (this.logs++ < 50) console.info(`[${this.id}] ${m}`); };
    return {
      pwm: (k, f, d) => { const o = ch(k); o.mode = 'pwm'; o.freq = num(f); o.duty = Math.max(0, Math.min(1, num(d))); o.inv = 0; },
      timer_pwm: (k, f, d, opts) => {
        const o = ch(k); o.mode = 'pwm'; o.freq = num(f); o.duty = Math.max(0, Math.min(1, num(d))); o.inv = 0;
        if (opts && typeof opts.complementary === 'number') { const c = ch(opts.complementary); c.mode = 'pwm'; c.freq = o.freq; c.duty = o.duty; c.inv = 1; }
      },
      dout: (k, b) => { const o = ch(k); o.mode = 'dout'; o.v = b ? 1 : 0; },
      dac: (k, v) => { const o = ch(k); o.mode = 'dac'; o.v = num(v); },
      clamp: (x, lo, hi) => Math.max(num(lo), Math.min(num(hi), num(x))),
      min: (a, b) => Math.min(num(a), num(b)), max: (a, b) => Math.max(num(a), num(b)), abs: x => Math.abs(num(x)),
      sqrt: x => Math.sqrt(num(x)), exp: x => Math.exp(num(x)), ln: x => Math.log(num(x)), log10: x => Math.log10(num(x)),
      sin: x => Math.sin(num(x)), cos: x => Math.cos(num(x)), tan: x => Math.tan(num(x)),
      atan: (y, x) => (x === undefined ? Math.atan(num(y)) : Math.atan2(num(y), num(x))),
      floor: x => Math.floor(num(x)), ceil: x => Math.ceil(num(x)), round: x => Math.round(num(x)), sign: x => Math.sign(num(x)),
      to_float: x => Number(x), to_int: x => Math.trunc(Number(x)), pi: () => Math.PI, range: (a, b) => ({ __range: true, a, b }),
      log: say, print: say,
      adc_config: unsupported('adc_config'), comp_config: unsupported('comp_config'), timer_every: unsupported('timer_every'),
    };
  }
  outV(o: OutCh, t: number): number {
    const vhi = this.p.vhi;
    if (o.mode === 'pwm') { const hi = o.freq > 0 && ((t * o.freq) % 1) < o.duty; return (o.inv ? !hi : hi) ? vhi : 0; }
    if (o.mode === 'dout') return o.v ? vhi : 0;
    if (o.mode === 'dac') return Math.max(0, Math.min(vhi, o.v));
    return 0;
  }
  gndNode() { return this.n[this.N + this.M]; }
  stampA(c: Ctx) {
    const g = this.gndNode();
    for (let k = 0; k < this.N; k++) stG(c, this.n[k], g, 1e-6);
    for (let j = 0; j < this.M; j++) stG(c, this.n[this.N + j], g, 1 / this.p.rout);
  }
  /** the output edges (ctrl.rs OutCh edge): the level the script or the PWM asks for, reached over tr. Before, an output
   *  jumped to its level at once (a tracking ADC's bits stepped where WASM's took 10 ns, and the steps after differed). */
  edges: Edge[] = [];
  stampZ(c: Ctx) {
    const g = this.gndNode();
    for (let j = 0; j < this.M; j++) { const v = this.edges[j].value(c.t); if (v) stI(c, g, this.n[this.N + j], v / this.p.rout); }
  }
  run(fnName: string, args: any[], t: number): boolean {
    if (!this.script || this.fatal) return false;
    try { this.script.call(fnName, args); return true; } catch (e) {
      const se = e instanceof ScriptError ? e : new ScriptError(String(e), 0, 0);
      const ms = t >= 1e-3 ? (t * 1e3).toPrecision(3) + ' ms' : (t * 1e6).toPrecision(3) + ' µs';
      this.fatal = /^exceeded/.test(se.message)
        ? { code: 'E_SCRIPT', message: `${this.id}: ${fnName}() ${se.message} at t = ${ms}.`, fix: 'Remove the endless loop or do less work per step.' }
        : { code: 'E_SCRIPT', message: `${this.id} line ${se.line} col ${se.col}: ${se.message} (in ${fnName}() at t = ${ms}).`, fix: `Fix the code of ${this.id}.` };
      return false;
    }
  }
  accept(c: Ctx) {
    const g = this.gndNode(), vg = nv(c, g);
    const pin = this.n.map(() => 0);
    let ig = 0;
    for (let k = 0; k < this.N; k++) { const i = (nv(c, this.n[k]) - vg) * 1e-6; pin[k] = i; ig -= i; }
    for (let j = 0; j < this.M; j++) {
      const i = -(this.edges[j].value(c.t) - (nv(c, this.n[this.N + j]) - vg)) / this.p.rout;
      pin[this.N + j] = i; ig -= i;
    }
    pin[this.N + this.M] = ig;
    this.pinI = pin;
    // the output levels at this point: a change restarts the integration (ctrl.rs accept returns changed)
    const lvl = this.outs.map(o => this.outV(o, c.t));
    if (lvl.some((v, j) => v !== this.lastLvl[j])) { this.changed = this.lastLvl.length > 0; this.lastLvl = lvl; }
    this.levels(c);
    if (!this.script) return;
    const before = JSON.stringify(this.outs);
    if (!this.started) { this.started = true; if (this.script.has('init')) this.run('init', [this.state], c.t); }
    const Ts = 1 / this.p.fs;
    let guard = 0;
    while (c.t + 1e-15 >= this.nextSample && guard++ < 1000 && !this.fatal) {
      const q = Math.pow(2, Math.round(this.p.bits)) - 1;
      const ain: number[] = [];
      for (let k = 0; k < this.N; k++) {
        const v = Math.max(0, Math.min(this.p.vref, nv(c, this.n[k]) - vg));
        ain.push(Math.round((v / this.p.vref) * q) / q * this.p.vref);
      }
      this.run('step', [this.state, this.nextSample, ain], c.t);
      this.nextSample += Ts;
    }
    if (guard >= 1000) this.nextSample = c.t + Ts;
    if (JSON.stringify(this.outs) !== before) { this.changed = true; this.lastLvl = this.outs.map(o => this.outV(o, c.t)); }
    this.levels(c);
  }
  /** ctrl.rs set_level: an output whose level changed starts its edge there (at the DC point it is there at once) */
  levels(c: Ctx) {
    for (let j = 0; j < this.M; j++) {
      const v = this.outV(this.outs[j], c.t), e = this.edges[j];
      if (e.target === v) continue;
      if (c.dc) this.edges[j] = new Edge(v, e.tr); else e.go(c.t, v);
    }
  }
  lastLvl: number[] = [];
  /** ctrl.rs next_breakpoint: the next sample, and the edges of the PWM outputs (this engine's PWM runs from t = 0) */
  nextBreakpoint(t: number) {
    const Ts = 1 / this.p.fs;
    let b = this.nextSample > t ? this.nextSample : this.nextSample + Ts;
    for (const e of this.edges) { const x = e.nextBreakpoint(t); if (x > t && x < b) b = x; }
    for (const o of this.outs) {
      if (o.mode !== 'pwm' || !(o.freq > 0) || o.duty <= 0 || o.duty >= 1) continue;
      const per = 1 / o.freq, k = Math.floor(t * o.freq);
      for (const x of [k * per + o.duty * per, (k + 1) * per, (k + 1) * per + o.duty * per]) if (x > t && x < b) b = x;
    }
    return b;
  }
  save() { return { state: this.state, outs: this.outs, nextSample: this.nextSample, started: this.started, code: this.lastCode, edges: this.edges.map(e => e.clone()), lastLvl: this.lastLvl.slice() }; }
  restore(s: any) {
    if (s && s.code === this.lastCode) {
      this.state = s.state; this.outs = s.outs.slice(0, this.M); this.nextSample = s.nextSample; this.started = s.started;
      if (Array.isArray(s.edges) && s.edges.length === this.M) this.edges = s.edges.map((e: Edge) => e.clone());
      if (Array.isArray(s.lastLvl)) this.lastLvl = s.lastLvl.slice();
    }
  }
  extra() {
    const e: Record<string, number> = {};
    this.outs.forEach((o, j) => { if (o.mode === 'pwm') e[`out${j}_duty`] = o.inv ? 1 - o.duty : o.duty; });
    return e;
  }
}

/* ------------------------------------------------------------ digital (behavioural, step-lagged) */
class Logic extends Dev {
  // datasheet extras (logic.rs): output levels voh / vol and input thresholds vil / vih with hysteresis, the rising and
  // falling delays tplh / tphl (tpd). Each output follows an edge that starts half its delay after the located input
  // crossing and takes the delay to go across (logic.rs accept, go_delayed). The input capacitance is not in this engine.
  spec: ParamSpec = { vdd: { def: 5, gt: 0 }, tpd: { def: 1e-8, min: 0 }, tplh: { def: undefined, min: 0 }, tphl: { def: undefined, min: 0 }, voh: { def: undefined }, vol: { def: undefined }, vil: { def: undefined }, vih: { def: undefined } };
  inb: boolean[] = [];
  level(hi: boolean): number { return hi ? this.p.voh ?? this.p.vdd : this.p.vol ?? 0; }
  /** logic.rs level: the output's source voltage for an edge value 0..1 */
  levelE(e: number): number { const lo = this.p.vol ?? 0, hi = this.p.voh ?? this.p.vdd; return this.p.voh == null && this.p.vol == null ? this.p.vdd * e : lo + (hi - lo) * e; }
  edges: Edge[] = [];
  tdir(up: boolean) { const tpd = Math.max(1e-11, this.p.tpd); return Math.max(1e-11, (up ? this.p.tplh : this.p.tphl) ?? tpd); }
  nextBreakpoint(t: number) { let b = Infinity; for (const e of this.edges) b = Math.min(b, e.nextBreakpoint(t)); return b; }
  /** logic.rs crossing: the time the input that changed the outputs crossed the mid level in this step, linear between
   *  the step's two points (the clock on a rising edge, else the last input to cross); the step's end when none did */
  crossing(c: Ctx, rising: boolean): number {
    if (!c.xp || c.tp === undefined) return c.t;
    const vth = this.p.vil != null || this.p.vih != null ? 0.5 * ((this.p.vil ?? this.p.vdd / 2) + (this.p.vih ?? this.p.vdd / 2)) : 0.5 * this.p.vdd;
    const at = (k: number) => {
      const n = this.n[k]; if (!(n > 0)) return null;
      const a = c.xp![n - 1], b = c.x[n - 1];
      if ((a > vth) === (b > vth) || a === b) return null;
      return c.tp! + (c.t - c.tp!) * Math.min(1, Math.max(0, (vth - a) / (b - a)));
    };
    const t = this.part.type;
    let r: number | null = null;
    if (rising) r = at(t === 'dff' || t === 'jkff' || t === 'tff' ? 1 : 0);
    else { const nin = this.n.length - this.outPins.length; for (let k = 0; k < nin; k++) { const x = at(k); if (x !== null && (r === null || x > r)) r = x; } }
    return Math.min(r ?? c.t, c.t);
  }
  perStep = true;
  out: boolean[] = [];
  outPins: number[] = [];
  state = 0;
  lastClk = false;
  rout = 50;
  setup() {
    const t = this.part.type;
    this.outPins = t === 'dff' || t === 'dlatch' || t === 'srlatch' ? [2, 3] : t === 'jkff' ? [5, 6] : t === 'tff' ? [4, 5] : t === 'counter4' ? [1, 2, 3, 4] : [this.n.length - 1];
    if (this.out.length !== this.outPins.length) this.out = this.outPins.map(() => false);
    if (this.outPins.length === 2) this.out[1] = !this.out[0];
    if (this.edges.length !== this.outPins.length) this.edges = this.out.map(b => new Edge(+b, this.tdir(b)));
  }
  stampA(c: Ctx) { for (const k of this.outPins) stG(c, this.n[k], 0, 1 / this.rout); }
  stampZ(c: Ctx) { this.outPins.forEach((k, j) => { const l = this.levelE(this.edges[j].value(c.t)); if (l) stI(c, 0, this.n[k], l / this.rout); }); }
  /** The outputs, stored bit and clock level the solution in c.x gives (no side effects): accept() takes them, event()
   *  compares them as logic.rs Logic::event does (a clocked part: the rising clock edge; a JK / T flip-flop also an
   *  asynchronous set or reset that changes the outputs; any other part: outputs that change). */
  want(c: Ctx): { next: boolean[]; state: number; lastClk: boolean; rise: boolean } {
    const th = this.p.vil != null || this.p.vih != null;
    const hi = (k: number) => {
      const v = nv(c, this.n[k]);
      if (!th) return v > this.p.vdd / 2;
      const il = this.p.vil ?? this.p.vdd / 2, ih = this.p.vih ?? this.p.vdd / 2;
      return v > Math.max(il, ih) ? true : v < Math.min(il, ih) ? false : !!this.inb[k];
    };
    const t = this.part.type;
    let next: boolean[] = this.out.slice(), state = this.state, lastClk = this.lastClk, rise = false;
    switch (t) {
      case 'not': next = [!hi(0)]; break;
      case 'and': next = [hi(0) && hi(1)]; break;
      case 'or': next = [hi(0) || hi(1)]; break;
      case 'nand': next = [!(hi(0) && hi(1))]; break;
      case 'nor': next = [!(hi(0) || hi(1))]; break;
      case 'xor': next = [hi(0) !== hi(1)]; break;
      case 'dff': { const clk = hi(1); rise = clk && !this.lastClk; if (rise) next = [hi(0), !hi(0)]; lastClk = clk; break; }
      // sequential parts (logic.rs): state = stored bit; set / reset asynchronous, active high
      case 'jkff': case 'tff': {
        const jk = t === 'jkff', s = hi(jk ? 3 : 2), r = hi(jk ? 4 : 3), clk = hi(1);
        rise = clk && !this.lastClk;
        let m = !!this.state;
        if (s !== r) m = s;
        else if (!s && rise) m = jk ? (hi(0) && hi(2) ? !m : hi(0) ? true : hi(2) ? false : m) : (hi(0) ? !m : m);
        state = +m; lastClk = clk;
        next = s && r ? [true, true] : [m, !m];
        break;
      }
      case 'dlatch': { const m = hi(1) ? hi(0) : !!this.state; state = +m; next = [m, !m]; break; }
      case 'srlatch': {
        const s = hi(0), r = hi(1);
        if (s && r) { state = 0; next = [false, false]; break; }
        const m = s ? true : r ? false : !!this.state; state = +m; next = [m, !m];
        break;
      }
      case 'counter4': {
        const clk = hi(0);
        rise = clk && !this.lastClk;
        if (rise) state = (this.state + 1) & 15;
        lastClk = clk;
        next = [0, 1, 2, 3].map(b => !!(state & (1 << b)));
        break;
      }
    }
    return { next, state, lastClk, rise };
  }
  dcAccept(c: Ctx) {
    const t = this.part.type;
    // logic.rs accept with dc: the clock level is taken, no edge acted on (rising needs !a.dc)
    if (t === 'dff' || t === 'jkff' || t === 'tff' || t === 'counter4') { this.lastClk = true; const w = this.want(c); this.lastClk = w.lastClk; }
    this.accept(c);
  }
  event(c: Ctx) {
    const t = this.part.type, w = this.want(c);
    const outs = () => w.next.some((b, j) => b !== this.out[j]);
    if (t === 'jkff' || t === 'tff') return w.rise || outs();
    if (t === 'dff' || t === 'counter4') return w.rise;
    return outs();
  }
  accept(c: Ctx) {
    const th = this.p.vil != null || this.p.vih != null;
    const w = this.want(c);
    this.state = w.state; this.lastClk = w.lastClk;
    this.pinI = this.n.map(() => 0);
    this.outPins.forEach((k, j) => { this.pinI[k] = -(this.levelE(this.edges[j].value(c.t)) - nv(c, this.n[k])) / this.rout; });
    let cross: number | null = null;
    w.next.forEach((b, j) => {
      if (b === this.out[j]) return;
      const td = this.tdir(b);
      if (c.dc) { this.edges[j] = new Edge(+b, td); return; }
      cross ??= this.crossing(c, w.rise);
      this.edges[j].goDelayed(c.t, Math.max(0, cross + 0.5 * td - c.t), +b);
      this.edges[j].tr = td;
    });
    if (th) {
      const il = this.p.vil ?? this.p.vdd / 2, ih = this.p.vih ?? this.p.vdd / 2;
      this.inb = this.n.map((n, k) => { const v = nv(c, n); return v > Math.max(il, ih) ? true : v < Math.min(il, ih) ? false : !!this.inb[k]; });
    }
    if (w.next.some((b, j) => b !== this.out[j])) this.changed = true;
    this.out = w.next; // output conductances are constant; only the rhs changes
  }
  save() { return { out: this.out, state: this.state, lastClk: this.lastClk }; }
  restore(s: any) { if (s && Array.isArray(s.out) && s.out.length === this.out.length) { this.out = s.out; this.state = s.state; this.lastClk = s.lastClk; this.edges = this.out.map(b => new Edge(+b, this.tdir(b))); } }
  snap() { return [this.save(), this.edges.map(e => e.clone()), this.inb.slice()]; }
  unsnap(s: any) { this.restore(s[0]); this.edges = s[1].map((e: Edge) => e.clone()); this.inb = s[2].slice(); }
}

/* ------------------------------------------------------------ transformers with windings (xfmr_wdg.rs, analog.rs XfmrMulti) */
/** a flux (or charge) state: q at the last accepted point and its derivative there; dq/dt = k q + hist (trapezoidal or
 *  backward Euler, the engine's rule for this step) */
class JFlux {
  /** q2: the state one accepted point before q (Gear-2); flux: a flux (else a charge: the JFET's gate charges) */
  q = 0; v = 0; q2 = 0;
  constructor(public flux = true) {}
  k(c: Ctx) { return ag0(c); }
  hist(c: Ctx) { return qhist(c, this.q, this.q2, this.v); }
  accept(c: Ctx, q: number) { this.v = ag0(c) * q + qhist(c, this.q, this.q2, this.v); this.q2 = this.q; this.q = q; }
  /** what accept(c, q) would store, recorded as an integration state */
  rec(c: Ctx, o: LteRec, q: number) { recState(c, o, c.dc ? this.q : q, ag0(c) * q + qhist(c, this.q, this.q2, this.v), this.flux); }
}
const jnum = (v: any): number | undefined => (typeof v === 'number' ? v : typeof v === 'boolean' ? +v : typeof v === 'string' && v.trim() !== '' && isFinite(Number(v)) ? Number(v) : undefined);
const jbool = (v: any) => (typeof v === 'boolean' ? v : typeof v === 'number' ? v !== 0 : typeof v === 'string' ? ['1', 'true', 'yes'].includes(v.trim().toLowerCase()) : false);
type XSec = { a: number; b: number; ratio: number; r: number; l: number; rs: number; ls: number };
/** xfmr_wdg.rs Model::from_part: sections of every winding, the core (lp / al / geom), saturation, core loss, eddy and
 *  skin branches and the winding capacitances. Errors in the same words. */
function xfmrModel(sp: Record<string, any>): { err: string[]; m?: any } {
  const err: string[] = [];
  let defs: any[];
  const wv = sp.windings;
  if (wv === undefined || wv === null) defs = [{ name: 'Pri', pins: ['P1', 'P2'], turns: [20] }, { name: 'Sec', pins: ['S1', 'S2'], turns: [20] }];
  else if (!Array.isArray(wv)) return { err: ['windings must be a list of winding objects'] };
  else if (!wv.length) return { err: ['windings is empty: a transformer needs at least one winding'] };
  else defs = wv;
  const num = (k: string, d: number) => { const x = jnum(sp[k]); return x === undefined ? d : x; };
  const W = defs.map((o: any, j: number) => {
    const name = typeof o?.name === 'string' && o.name.trim() ? o.name.trim() : `W${j + 1}`;
    const turns: number[] = Array.isArray(o?.turns) ? o.turns.map((t: any) => jnum(t) ?? NaN) : [];
    const pins: string[] = Array.isArray(o?.pins) ? o.pins.map((x: any) => String(x ?? '').trim()) : [];
    if (!turns.length) err.push(`winding ${name} has no sections: give turns, e.g. [20] (one number per section between taps)`);
    const bad = turns.findIndex(t => !(isFinite(t) && t > 0));
    if (bad >= 0) err.push(`winding ${name}: section ${bad + 1} has turns ${o.turns[bad]} but needs a number above 0`);
    if (pins.length !== turns.length + 1) err.push(`winding ${name} has ${turns.length} sections so it needs ${turns.length + 1} pins, but lists ${pins.length}`);
    const f = (k: string) => jnum(o?.[k]);
    return { name, pins, turns, rev: turns.map((_, k) => jbool(Array.isArray(o?.rev) ? o.rev[k] : false)), flip: jbool(o?.flip), r: f('r'), awg: f('awg'), dwire: f('dwire'), mlt: f('mlt'),
      par: (f('par') ?? 1) >= 1 ? f('par') ?? 1 : 1, llk: f('llk'), cw: Math.max(0, f('cw') ?? 0), cint: Math.max(0, f('cint') ?? 0) };
  });
  if (err.length) return { err };
  const nref = W[0].turns.reduce((a: number, b: number) => a + b, 0);
  const core = String(sp.core ?? '').trim().toLowerCase();
  const k = num('k', 0.999), lp = num('lp', 1e-3);
  const ae = num('ae', 0), le = num('le', 0), mur = num('mur', 0), lg = num('lg', 0), fringe = num('fringe', 1);
  let lm: number;
  if (core === 'al') { const al = num('al', 0); if (!(al > 0)) err.push('core = al needs the inductance factor al (H per turn squared, e.g. 1u for 1000 nH)'); lm = al * nref * nref; }
  else if (core === 'geom') {
    if (!(ae > 0 && le > 0 && mur > 0)) err.push('core = geom needs ae (m^2), le (m) and mur');
    const MU0 = 4e-7 * Math.PI, rel = Math.max(le, 1e-30) / (MU0 * Math.max(mur, 1e-30) * Math.max(ae, 1e-30)) + lg / (MU0 * Math.max(ae, 1e-30) * Math.max(fringe, 1e-3));
    lm = nref * nref / rel;
  } else lm = W[0].llk !== undefined ? lp - W[0].llk : k * lp;
  if (!(isFinite(lm) && lm > 0)) err.push(`the magnetising inductance of winding ${W[0].name} comes out as ${lm.toExponential()} H: the leakage must be below Lp`);
  const temp = num('temp', 20), rsk = num('rsk', 0), fsk = num('fsk', 0), rce = num('rce', 0), fce = num('fce', 0);
  if (rsk > 0 && !(fsk > 0)) err.push('rsk (the rise of the winding resistance at high frequency) needs fsk, the frequency (Hz) where it sets in');
  if (rce > 0 && !(fce > 0)) err.push('rce (the eddy-current loss resistance) needs fce, the frequency (Hz) above which that loss stops growing');
  if (err.length) return { err };
  const secs: XSec[] = [], caps: [number, number, number][] = [], wm: { first: number; n: number; cw: number; cint: number }[] = [];
  let first = 0;
  for (const d of W) {
    const nj = d.turns.reduce((a: number, b: number) => a + b, 0), lmj = lm * (nj / nref) * (nj / nref);
    const llk = d.llk ?? lmj * (1 - k) / k;
    const dia = d.awg !== undefined ? 0.127e-3 * Math.pow(92, (36 - d.awg) / 39) : d.dwire !== undefined ? d.dwire * 1e-3 : undefined;
    const rw = d.r !== undefined ? d.r : dia !== undefined && d.mlt !== undefined ? 1.724e-8 * (1 + 0.00393 * (temp - 20)) * nj * d.mlt / (Math.PI * dia * dia / 4 * Math.max(1, d.par)) : 0;
    const r = Math.max(rw, 1e-6);
    d.turns.forEach((n: number, i: number) => {
      const sg = (d.flip ? -1 : 1) * (d.rev[i] ? -1 : 1), rk = r * n / nj, rs = rk * rsk;
      secs.push({ a: first + i, b: first + i + 1, ratio: sg * n / nref, r: rk, l: llk * n / nj, rs, ls: rs > 0 ? rs / (2 * Math.PI * fsk) : 0 });
    });
    wm.push({ first, n: d.pins.length, cw: d.cw, cint: d.cint });
    first += d.pins.length;
  }
  const bsat = num('bsat', 0), satOn = num('sat', 1) !== 0 && bsat > 0 && ae > 0;
  let lamC = 0, lSat = 0, i0 = 0;
  if (satOn) { lamC = nref * bsat * ae; lSat = Math.min(0.9, Math.max(1e-4, num('lsat', 0.02))) * lm; i0 = lamC / (lm - lSat); }
  const knee = Math.min(40, Math.max(1, num('knee', 4)));
  let rc = 0;
  if (sp.rc !== undefined) rc = num('rc', 0);
  else if (sp.pv !== undefined && ae > 0 && le > 0 && sp.pv_f !== undefined && sp.pv_b !== undefined) { const vr = 2 * Math.PI * num('pv_f', 0) * nref * ae * num('pv_b', 0) / Math.SQRT2; rc = vr * vr / (num('pv', 0) * ae * le); }
  const gCore = rc > 0 && isFinite(rc) ? 1 / rc : 0;
  wm.forEach((w, j) => {
    const f = w.first, l = w.first + w.n - 1;
    if (w.cw > 0) caps.push([f, l, w.cw]);
    if (j > 0 && w.cint > 0) { caps.push([f, wm[0].first, w.cint / 2]); caps.push([l, wm[0].first + wm[0].n - 1, w.cint / 2]); }
  });
  const [re, leE] = rce > 0 ? [rce, rce / (2 * Math.PI * fce)] : [0, 0];
  return { err, m: { secs, npins: first, lm, lSat, lamC, i0, knee, gCore, caps, re, le: leE } };
}
class XfmrWdg extends Dev {
  spec: ParamSpec = {};
  // xfmr_wdg.rs: every section is a branch V(a) - V(b) = ratio vm + (r + L d/dt) i (+ the skin branch rs || ls), the core
  // the pair vm (internal node) and im (branch): im + vm / Rc (+ eddy) - sum ratio_k i_k = 0 and vm = d lambda(im) / dt,
  // lambda linear (Lm im) or saturating (L_sat im + lam_c x / (1 + |x|^knee)^(1/knee), x = im / i0). No inductance matrix.
  nl = true; iter = true;
  m: any = null; nSk = 0;
  st: JFlux[] = []; sk: JFlux[] = []; core = new JFlux(); ed = new JFlux(); cst: JCapState[] = [];
  skIdx: number[] = [];
  lim = 0;
  setup() {
    const r = xfmrModel(this.part.p ?? {});
    if (r.err.length) { this.m = null; this.loadDiags = [{ code: 'E_PARAM', message: `${this.id} ${r.err.join(', ')}.`, fix: `Fix the windings or the core settings of ${this.id}.` }]; return; }
    const m = r.m;
    if (m.npins !== this.n.length) { this.m = null; this.loadDiags = [{ code: 'E_MODEL', message: `${this.id} has ${this.n.length} pins but its windings define ${m.npins}.`, fix: `Change the windings of ${this.id} back, or re-place it from the library.` }]; return; }
    this.loadDiags = [];
    const same = this.m && this.m.secs.length === m.secs.length;
    this.m = m;
    this.nInternal = 1;
    this.skIdx = []; let ns = 0;
    for (const sc of m.secs) this.skIdx.push(sc.rs > 0 ? ns++ : -1);
    this.nSk = ns;
    this.nBranch = 1 + m.secs.length + ns + (m.re > 0 ? 1 : 0);
    if (!same) { this.st = m.secs.map(() => new JFlux()); this.sk = Array.from({ length: ns }, () => new JFlux()); this.cst = m.caps.map(() => new JCapState()); }
  }
  get vm() { return this.internal[0]; }
  lambda(im: number): [number, number] {
    const m = this.m;
    if (m.lamC === 0) return [m.lm * im, m.lm];
    const x = im / m.i0, n = m.knee, q = 1 + Math.pow(Math.abs(x), n);
    const q1n = Math.pow(q, 1 / n), dh = Math.pow(q, -(n + 1) / n);
    return [m.lSat * im + m.lamC * x / q1n, m.lSat + (m.lm - m.lSat) * dh];
  }
  stampNL(c: Ctx) {
    const m = this.m;
    if (!m) return;
    const vmr = this.vm - 1, imr = this.br;
    m.secs.forEach((sc: XSec, k: number) => {
      const br = this.br + 1 + k, a = this.n[sc.a] - 1, b = this.n[sc.b] - 1;
      at(c, a, br, 1); at(c, b, br, -1); at(c, br, a, 1); at(c, br, b, -1);
      at(c, br, vmr, -sc.ratio); at(c, imr, br, -sc.ratio);
      if (sc.l > 0) { const f = this.st[k], ag0 = f.k(c); at(c, br, br, -(sc.r + ag0 * sc.l)); c.z[br] += f.hist(c); }
      else at(c, br, br, -sc.r);
      const s = this.skIdx[k];
      if (s >= 0) {
        // (rs || ls) in series: v = rs (i - iL), ls diL/dt = v
        const ib = this.br + 1 + m.secs.length + s, f = this.sk[s], ag0 = f.k(c);
        at(c, br, br, -sc.rs); at(c, br, ib, sc.rs); at(c, ib, br, sc.rs);
        at(c, ib, ib, -(sc.rs + ag0 * sc.ls)); c.z[ib] += f.hist(c);
      }
    });
    if (m.re > 0) {
      const ie = this.br + 1 + m.secs.length + this.nSk, ag0 = this.ed.k(c);
      at(c, imr, ie, 1); at(c, ie, vmr, 1); at(c, ie, ie, -(m.re + ag0 * m.le)); c.z[ie] += this.ed.hist(c);
    }
    at(c, imr, imr, 1); at(c, imr, vmr, m.gCore); at(c, vmr, vmr, 1);
    const im = c.x[imr], [lam, dl] = this.lambda(im), ag0 = this.core.k(c);
    // vm - d lambda / dt = 0, linearised at the iterate: d lambda/dt = ag0 lambda + hist
    at(c, vmr, imr, -ag0 * dl);
    c.z[vmr] += ag0 * lam + this.core.hist(c) - ag0 * dl * im;
    this.lim = im;
    m.caps.forEach(([a, b, cv]: [number, number, number], k: number) => {
      const st = this.cst[k]; stG(c, this.n[a], this.n[b], st.k(c) * cv); stI(c, this.n[a], this.n[b], st.hist(c, cv * st.v));
    });
  }
  update(c: Ctx) {
    if (!this.m || this.m.lamC === 0) return 0;
    const im = c.x[this.br], d = Math.abs(im - this.lim) / (1e-12 + 1e-3 * Math.max(Math.abs(im), Math.abs(this.lim)));
    return d > 1 ? d : 0;
  }
  accept(c: Ctx) {
    const m = this.m, pin = this.n.map(() => 0);
    if (!m) { this.pinI = pin; return; }
    m.secs.forEach((sc: XSec, k: number) => {
      const i = c.x[this.br + 1 + k];
      pin[sc.a] += i; pin[sc.b] -= i;
      if (sc.l > 0) this.st[k].accept(c, sc.l * i);
      const s = this.skIdx[k];
      if (s >= 0) this.sk[s].accept(c, sc.ls * c.x[this.br + 1 + m.secs.length + s]);
    });
    if (m.re > 0) this.ed.accept(c, m.le * c.x[this.br + 1 + m.secs.length + this.nSk]);
    this.core.accept(c, this.lambda(c.x[this.br])[0]);
    m.caps.forEach(([a, b, cv]: [number, number, number], k: number) => {
      const v = nv(c, this.n[a]) - nv(c, this.n[b]), st = this.cst[k];
      st.accept(c, cv * v, cv * st.v, v); pin[a] += st.i; pin[b] -= st.i;
    });
    this.pinI = pin;
  }
  lte(c: Ctx, o: LteRec) {
    const m = this.m;
    if (!m) return;
    m.secs.forEach((sc: XSec, k: number) => {
      if (sc.l > 0) this.st[k].rec(c, o, sc.l * c.x[this.br + 1 + k]);
      const s = this.skIdx[k];
      if (s >= 0) this.sk[s].rec(c, o, sc.ls * c.x[this.br + 1 + m.secs.length + s]);
    });
    if (m.re > 0) this.ed.rec(c, o, m.le * c.x[this.br + 1 + m.secs.length + this.nSk]);
    this.core.rec(c, o, this.lambda(c.x[this.br])[0]);
    m.caps.forEach(([a, b, cv]: [number, number, number], k: number) => {
      const st = this.cst[k]; st.rec(c, o, cv * (nv(c, this.n[a]) - nv(c, this.n[b])), cv * st.v);
    });
  }
  save() { return { st: this.st.map(f => [f.q, f.v]), sk: this.sk.map(f => [f.q, f.v]), core: [this.core.q, this.core.v], ed: [this.ed.q, this.ed.v], c: this.cst.map(x => [x.v, x.i]) }; }
  restore(s: any) {
    if (!s || !Array.isArray(s.st) || s.st.length !== this.st.length) return;
    s.st.forEach((x: number[], k: number) => { [this.st[k].q, this.st[k].v] = x; });
    if (Array.isArray(s.sk) && s.sk.length === this.sk.length) s.sk.forEach((x: number[], k: number) => { [this.sk[k].q, this.sk[k].v] = x; });
    [this.core.q, this.core.v] = s.core; [this.ed.q, this.ed.v] = s.ed;
    if (Array.isArray(s.c) && s.c.length === this.cst.length) s.c.forEach((x: number[], k: number) => { [this.cst[k].v, this.cst[k].i] = x; });
  }
}
/** analog.rs windings: (pin a, pin b, turns ratio to the first) per variant */
function multiWindings(variant: string | undefined, p: Record<string, number>): [number, number, number][] {
  const r = p.ratio;
  switch (variant) {
    case 'ct_pri': return [[0, 1, 0.5], [1, 2, 0.5], [3, 4, r]];
    case 'dual': return [[0, 1, 1], [2, 3, r], [4, 5, p.ratio2 ?? r]];
    case 'flyback': return [[0, 1, 1], [2, 3, p.ratio_aux], [4, 5, r]];
    case 'current': return [[0, 1, 1], [2, 3, p.n]];
    default: return [[0, 1, 1], [2, 3, 0.5 * r], [3, 4, 0.5 * r]];
  }
}
class XfmrMulti extends Dev {
  spec: ParamSpec = { lp: { def: 1e-3, gt: 0 }, ratio: { def: 1, gt: 0 }, ratio2: { def: undefined, gt: 0 }, ratio_aux: { def: 0.2, gt: 0 }, k: { def: undefined, min: 0, max: 1 }, rp: { def: 0, min: 0 }, rs: { def: 0, min: 0 }, n: { def: 100, gt: 0 } };
  // analog.rs XfmrMulti: coupled windings, L_i = lp n_i^2, M_ij = k sqrt(L_i L_j) (k 0.999, flyback 0.98), each a branch with
  // its resistance (rp on the first, rs on the others, at least 1 uOhm) and its flux sum_j M_ij i_j
  w: [number, number, number][] = []; M: number[][] = []; fx: JFlux[] = [];
  setup() {
    this.w = multiWindings(this.part.variant, this.p);
    const k = this.p.k ?? (this.part.variant === 'flyback' ? 0.98 : 0.999), L = this.w.map(x => this.p.lp * x[2] * x[2]);
    this.M = L.map((li, i) => L.map((lj, j) => (i === j ? li : k * Math.sqrt(li * lj))));
    this.nBranch = this.w.length;
    if (this.fx.length !== this.w.length) this.fx = this.w.map(() => new JFlux());
  }
  stampA(c: Ctx) {
    this.w.forEach(([a, b], i) => {
      const br = this.br + i, ra = this.n[a] - 1, rb = this.n[b] - 1, kk = this.fx[i].k(c);
      at(c, ra, br, 1); at(c, rb, br, -1); at(c, br, ra, 1); at(c, br, rb, -1);
      at(c, br, br, -Math.max(i === 0 ? this.p.rp : this.p.rs, 1e-6));
      this.w.forEach((_, j) => at(c, br, this.br + j, -kk * this.M[i][j]));
    });
  }
  stampZ(c: Ctx) { this.w.forEach((_, i) => { c.z[this.br + i] += this.fx[i].hist(c); }); }
  accept(c: Ctx) {
    const pin = this.n.map(() => 0);
    this.w.forEach(([a, b], i) => {
      const cur = c.x[this.br + i]; pin[a] += cur; pin[b] -= cur;
      this.fx[i].accept(c, this.w.reduce((s, _, j) => s + this.M[i][j] * c.x[this.br + j], 0));
    });
    this.pinI = pin;
  }
  lte(c: Ctx, o: LteRec) { this.w.forEach((_, i) => this.fx[i].rec(c, o, this.w.reduce((s, _, j) => s + this.M[i][j] * c.x[this.br + j], 0))); }
  save() { return this.fx.map(f => [f.q, f.v]); }
  restore(s: any) { if (Array.isArray(s) && s.length === this.fx.length) s.forEach((x: number[], k: number) => { [this.fx[k].q, this.fx[k].v] = x; }); }
}

/* ------------------------------------------------------------ coupled inductors with a full inductance matrix (ind_matrix.rs) */
/** ind_matrix.rs R_MIN: the smallest series resistance of a winding (ohm); a nano-ohm keeps a shorted winding well posed
 *  at DC */
export const IND_MATRIX_R_MIN = 1e-9;
/** ind_matrix.rs MAX_WINDINGS: a 256 x 256 matrix is already 65 536 numbers in one record */
export const IND_MATRIX_MAX_WINDINGS = 256;
/** The Rust `number()` / `parse_value()` reading of a matrix entry, r or n: a number, or SPICE-style text ("10m", "6mH",
 *  "2.2e-3"), with the text forms of inf / nan that Rust's f64 parse takes. Undefined where Rust has None. */
function indMatrixNumber(v: any): number | undefined {
  if (typeof v === 'number') return v;
  if (typeof v === 'string' && v.trim() !== '') {
    const s = v.trim();
    // a plain number in full, overflow included ("1e999" is inf in Rust's parse); engineValue would turn it into NaN
    if (/^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/i.test(s)) return Number(s);
    if (/^[+-]?(?:inf|infinity)$/i.test(s)) return s[0] === '-' ? -Infinity : Infinity;
    if (/^[+-]?nan$/i.test(s)) return NaN;
    const x = engineValue(v);
    return Number.isNaN(x) ? undefined : x;
  }
  return undefined;
}
/** ind_matrix.rs Model::from_part: the inductance matrix `l` (n rows of n numbers, H; finite, symmetric, positive
 *  diagonal, each off-diagonal within the geometric mean of its two self inductances), the optional winding count `n`
 *  (default: the rows of l) and the per-winding series resistance `r` (ohm, default R_MIN). Error text as the Rust
 *  parser has it. */
export function indMatrixModel(sp: Record<string, any>): { err?: string; m?: { n: number; l: number[]; r: number } } {
  const v = sp.l;
  if (v === undefined || v === null) return { err: 'the inductance matrix l is missing' };
  if (!Array.isArray(v)) return { err: 'l must be a list of rows of numbers' };
  const rows: any[][] = [];
  for (const r of v) { if (!Array.isArray(r)) return { err: 'l must be a list of rows of numbers' }; rows.push(r); }
  const n = rows.length;
  if (n === 0) return { err: 'l is empty' };
  if (n > IND_MATRIX_MAX_WINDINGS) return { err: `l has ${n} windings, the limit is ${IND_MATRIX_MAX_WINDINGS}` };
  for (let i = 0; i < n; i++) if (rows[i].length !== n) return { err: `row ${i + 1} of l has ${rows[i].length} values for ${n} windings` };
  const l: number[] = new Array(n * n).fill(0);
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < n; j++) {
      const x = indMatrixNumber(rows[i][j]);
      if (x === undefined) return { err: `l[${i + 1},${j + 1}] is not a number` };
      if (!Number.isFinite(x)) return { err: `l[${i + 1},${j + 1}] is not finite` };
      l[i * n + j] = x;
    }
  }
  if (sp.n !== undefined && sp.n !== null) {
    const k = indMatrixNumber(sp.n);
    if (k === undefined) return { err: 'n is not a number' };
    if (Math.abs(k - n) > 1e-9) return { err: `n = ${k} but l has ${n} rows` };
  }
  for (let i = 0; i < n; i++) {
    if (!(l[i * n + i] > 0)) return { err: `l[${i + 1},${i + 1}] = ${l[i * n + i]} must be above 0` };
    for (let j = i + 1; j < n; j++) {
      const a = l[i * n + j], b = l[j * n + i];
      if (Math.abs(a - b) > 1e-9 * (Math.abs(a) + Math.abs(b)) + 1e-18) return { err: `l is not symmetric: l[${i + 1},${j + 1}] = ${a} but l[${j + 1},${i + 1}] = ${b}` };
      // an off-diagonal entry cannot exceed the geometric mean of its two self inductances
      if (Math.abs(a) > Math.sqrt(l[i * n + i] * l[j * n + j]) * (1 + 1e-9)) return { err: `l[${i + 1},${j + 1}] = ${a} is larger than sqrt(l[${i + 1},${i + 1}] l[${j + 1},${j + 1}])` };
    }
  }
  let r = IND_MATRIX_R_MIN;
  if (sp.r !== undefined && sp.r !== null) {
    const x = indMatrixNumber(sp.r);
    if (x === undefined || !Number.isFinite(x) || x < 0) return { err: 'r must be a number of 0 or more' };
    r = Math.max(x, IND_MATRIX_R_MIN);
  }
  return { m: { n, l, r } };
}
/** ind_matrix.rs cholesky: the Cholesky test of an n x n symmetric matrix given row-major, `[smallest pivot, true]`
 *  when every pivot is above zero (a physical coupled-inductor matrix), `[the pivot, false]` at the first that is not.
 *  The engine runs an indefinite matrix as ngspice does; the catalogue uses this check before it builds a record. */
export function cholesky(m: number[], n: number): [number, boolean] {
  const a = m.slice();
  let minPivot = Infinity;
  for (let i = 0; i < n; i++) {
    for (let j = 0; j <= i; j++) {
      let s = a[i * n + j];
      for (let t = 0; t < j; t++) s -= a[i * n + t] * a[j * n + t];
      if (i === j) {
        if (!(s > 0) || !Number.isFinite(s)) return [s, false];
        if (s < minPivot) minPivot = s;
        a[i * n + i] = Math.sqrt(s);
      } else a[i * n + j] = s / a[j * n + j];
    }
  }
  return [minPivot, true];
}
/** ind_matrix.rs matrix_is_positive_definite: all Cholesky pivots above zero. */
export function matrixIsPositiveDefinite(m: number[], n: number): boolean { return cholesky(m, n)[1]; }
/** ind_matrix.rs IndMatrix: v(a_k) - v(b_k) = r i_k + d/dt sum_j L_kj i_j, k = 0 .. n-1. Pins: winding k is pins 2k (a,
 *  current in) and 2k+1 (b). The flux linkage of winding k is one integration state, q_k = sum_j L_kj i_j, so no matrix is
 *  inverted anywhere: DC, transient and the small-signal analyses all use the matrix as given (the JS engine has DC and
 *  transient; AC is not an analysis of this engine for any part). Each winding carries at least R_MIN in series. */
class IndMatrix extends Dev {
  spec: ParamSpec = {};
  m: { n: number; l: number[]; r: number } | null = null;
  fx: JFlux[] = [];
  setup() {
    // Rust Device::update returns Ok(false) on a matrix it cannot take and the live engine keeps the part as it was: an
    // edit that does not parse leaves the running model in place (m stays what it was; null on the first load)
    const prev = this.m;
    const r = indMatrixModel(this.part.p ?? {});
    if (r.err !== undefined) {
      this.m = prev; this.loadDiags = [{ code: 'E_PARAM', message: `${this.id} (ind_matrix): ${r.err}.`, fix: `Fix the inductance matrix of ${this.id}: l is a list of n rows of n numbers (H), symmetric, positive diagonal.` }];
      return;
    }
    const m = r.m!;
    if (m.n * 2 !== this.n.length) {
      this.m = prev; this.loadDiags = [{ code: 'E_MODEL', message: `${this.id} has ${this.n.length} pins, but its inductance matrix needs ${2 * m.n}.`, fix: `Change the windings of ${this.id} back, or re-place it from the library.` }];
      return;
    }
    this.loadDiags = [];
    const same = prev !== null && prev.n === m.n;
    this.m = m;
    this.nBranch = m.n;
    if (!same || this.fx.length !== m.n) this.fx = Array.from({ length: m.n }, () => new JFlux());
  }
  /** the flux linkage of winding w at the solution in c.x: q_w = sum_j L_wj i_j */
  q(c: Ctx, w: number) { const m = this.m!, n = m.n; let s = 0; for (let j = 0; j < n; j++) s += m.l[w * n + j] * c.x[this.br + j]; return s; }
  // ind_matrix.rs load: v(a_w) - v(b_w) - r i_w - d/dt sum_j L_wj i_j = 0, with the flux state q_w = sum_j L_wj i_j. The
  // matrix takes -ag0 L_wj (and -r on the diagonal); the right-hand side cq - ag0 q_w is the state's history (qhist).
  stampA(c: Ctx) {
    const m = this.m;
    if (!m) return;
    const n = m.n, k = ag0(c);
    for (let w = 0; w < n; w++) {
      const a = row(this.n[2 * w]), b = row(this.n[2 * w + 1]), br = this.br + w;
      at(c, a, br, 1); at(c, b, br, -1); at(c, br, a, 1); at(c, br, b, -1);
      at(c, br, br, -m.r);
      for (let j = 0; j < n; j++) at(c, br, this.br + j, -k * m.l[w * n + j]);
    }
  }
  stampZ(c: Ctx) {
    const m = this.m;
    if (!m) return;
    for (let w = 0; w < m.n; w++) c.z[this.br + w] += this.fx[w].hist(c);
  }
  accept(c: Ctx) {
    const m = this.m;
    if (!m) return;
    const pin = this.n.map(() => 0);
    for (let w = 0; w < m.n; w++) {
      const i = c.x[this.br + w];
      pin[2 * w] += i; pin[2 * w + 1] -= i;
      this.fx[w].accept(c, this.q(c, w));
    }
    this.pinI = pin;
  }
  /** ind_matrix.rs load's integrate: one flux state per winding (the flux q_w, whose derivative is the winding's
   *  inductive voltage) */
  lte(c: Ctx, o: LteRec) {
    const m = this.m;
    if (!m) return;
    for (let w = 0; w < m.n; w++) this.fx[w].rec(c, o, this.q(c, w));
  }
  save() { return this.fx.map(f => [f.q, f.v]); }
  restore(s: any) { if (Array.isArray(s) && s.length === this.fx.length) s.forEach((x: number[], k: number) => { [this.fx[k].q, this.fx[k].v] = x; }); }
}

/* ------------------------------------------------------------ single gate units (digital.rs Chip, type gate)
 * The combinational `gate` variants without supply pins (and2..and8, nand, or, nor, xor2, xnor2, buf, inv, the Schmitt
 * buf_st / inv_st, tri_buf / tri_inv with an active-low oe), as digital.rs Chip builds them with the HC family: the inputs
 * switch at vcc / 2 (Schmitt: +- 0.075 vcc), 3.5 pF each to ground; the output follows after tpd (9 ns, inertial: a pulse
 * shorter than tpd never reaches it) with a 6 ns edge, 50 ohm to the internal vcc (5 V) when high and 40 ohm to ground
 * when low (od = 1: no high side). Variants with supply pins (_p) and the flip-flop, counter and table units are not in
 * this engine: they are left open and named (E_MODEL). */
const GATE_BASES = ['and2', 'and3', 'and4', 'and8', 'nand2', 'nand3', 'nand4', 'nand8', 'or2', 'or3', 'or4', 'or8', 'nor2', 'nor3', 'nor4', 'nor8', 'xor2', 'xnor2', 'buf', 'inv', 'buf_st', 'inv_st', 'tri_buf', 'tri_inv'];
class Gate extends Dev {
  spec: ParamSpec = { vcc: { def: 5 }, tpd: { def: undefined, min: 0 }, od: { def: 0 }, rout: { def: undefined, gt: 0 }, schmitt: { def: 0 } };
  ok = true; base = 'nand2'; nin = 2; schmitt = false;
  rh = 50; rl = 40; tpd = 9e-9;
  lvl = new Edge(0, 6e-9); oe = new Edge(1, 6e-9);
  lv = 0; outNow = 0; oeNow = 1;
  q: [number, number, number][] = [];
  cin: JCapState[] = [];
  perStep = true;
  setup() {
    const v = this.part.variant ?? 'nand2';
    this.ok = GATE_BASES.includes(v);
    this.loadDiags = this.ok ? [] : [{ code: 'E_MODEL', message: `The JS live engine has no model for type "gate" variant ${v} (${this.id}), so it is left open.`, fix: 'Use the WASM engine or Simulate for this part type.', severity: 'warning' }];
    this.base = v;
    this.nin = this.part.pins.length - 1;
    this.schmitt = this.p.schmitt >= 0.5 || v.includes('_st');
    if (this.p.rout != null) { this.rh = Math.max(1e-3, this.p.rout); this.rl = this.rh; } else { this.rh = 50; this.rl = 40; }
    this.tpd = this.p.tpd != null ? this.p.tpd : 9e-9;
    while (this.cin.length < this.nin) this.cin.push(new JCapState());
  }
  /** input levels at the solution (hysteretic for Schmitt inputs) */
  read(c: Ctx) {
    const vcc = Math.max(0, this.p.vcc), th = 0.5 * vcc, h = this.schmitt ? 0.075 * vcc : 0;
    let b = 0;
    for (let k = 0; k < this.nin; k++) {
      const v = nv(c, this.n[k]), was = (this.lv >> k & 1) === 1;
      if (was ? v > th - h : v > th + h) b |= 1 << k;
    }
    return b;
  }
  /** outputs and enables for input levels i */
  evalOut(i: number): [number, number] {
    const v = this.base, bit = (k: number) => (i >> k & 1) === 1, m = (1 << this.nin) - 1;
    if (v.startsWith('tri')) return [+(bit(0) !== v.endsWith('inv')), bit(1) ? 0 : 1];
    if (v === 'buf' || v === 'buf_st') return [+bit(0), 1];
    if (v === 'inv' || v === 'inv_st') return [+!bit(0), 1];
    if (v === 'xor2') return [+(bit(0) !== bit(1)), 1];
    if (v === 'xnor2') return [+(bit(0) === bit(1)), 1];
    const and = (i & m) === m, or = (i & m) !== 0;
    if (v.startsWith('nand')) return [+!and, 1];
    if (v.startsWith('and')) return [+and, 1];
    if (v.startsWith('nor')) return [+!or, 1];
    return [+or, 1];
  }
  /** (high-side g to vcc, low-side g to ground) at time t */
  g(t: number): [number, number] {
    const s = this.lvl.value(t), e = this.oe.value(t);
    return [(this.p.od >= 0.5 ? 0 : e * s / this.rh) + 1e-9, e * (1 - s) / this.rl + 1e-9];
  }
  stampA(c: Ctx) {
    if (!this.ok) return;
    const [gh, gl] = this.g(c.t), out = this.n[this.nin];
    stG(c, out, 0, gh + gl);
    for (let k = 0; k < this.nin; k++) stG(c, this.n[k], 0, this.cin[k].k(c) * 3.5e-12);
  }
  stampZ(c: Ctx) {
    if (!this.ok) return;
    const [gh] = this.g(c.t);
    stI(c, 0, this.n[this.nin], gh * this.p.vcc);
    for (let k = 0; k < this.nin; k++) stI(c, this.n[k], 0, this.cin[k].hist(c, 3.5e-12 * this.cin[k].v));
  }
  event(c: Ctx) { return this.ok && !c.dc && this.read(c) !== this.lv; }
  nextBreakpoint(t: number) {
    let b = this.q.length && this.q[0][0] > t ? this.q[0][0] : Infinity;
    return Math.min(b, this.lvl.nextBreakpoint(t), this.oe.nextBreakpoint(t));
  }
  apply(t: number, o: number, e: number, now: boolean) {
    let ch = false;
    if (now) {
      if (this.lvl.target !== o || this.oe.target !== e) ch = true;
      this.lvl = new Edge(o, this.lvl.tr); this.oe = new Edge(e, this.oe.tr);
    } else {
      if (this.lvl.target !== o) { this.lvl.go(t, o); ch = true; }
      if (this.oe.target !== e) { this.oe.go(t, e); ch = true; }
    }
    this.outNow = o; this.oeNow = e;
    return ch;
  }
  accept(c: Ctx) { this.take(c, !!c.dc); }
  dcAccept(c: Ctx) { this.take(c, true); }
  /** digital.rs Chip: the input capacitors are Cap2 states */
  lte(c: Ctx, o: LteRec) {
    if (!this.ok) return;
    for (let k = 0; k < this.nin; k++) { const v = nv(c, this.n[k]); this.cin[k].rec(c, o, 3.5e-12 * v, 3.5e-12 * this.cin[k].v); }
  }
  take(c: Ctx, dc: boolean) {
    if (!this.ok) return;
    const t = c.t;
    // pin currents of the solution: the input capacitors and the output stage
    const [gh, gl] = this.g(t), out = this.n[this.nin], vo = nv(c, out);
    const pin = this.n.map(() => 0);
    for (let k = 0; k < this.nin; k++) {
      const v = nv(c, this.n[k]);
      if (!dc) this.cin[k].accept(c, 3.5e-12 * v, 3.5e-12 * this.cin[k].v, v); else { this.cin[k].v = v; this.cin[k].i = 0; }
      pin[k] = this.cin[k].i;
    }
    pin[this.nin] = gh * (vo - this.p.vcc) + gl * vo;
    this.pinI = pin;
    let ch = false;
    const lv = this.read(c);
    if (lv !== this.lv || dc) {
      this.lv = lv;
      const [o, e] = this.evalOut(lv);
      if (dc) { this.q = []; ch = this.apply(t, o, e, true) || ch; }
      else {
        const last = this.q.length ? [this.q[this.q.length - 1][1], this.q[this.q.length - 1][2]] : [this.outNow, this.oeNow];
        if (o === this.outNow && e === this.oeNow && this.q.length) { this.q = []; ch = true; } // inertial delay
        else if (o !== last[0] || e !== last[1]) { this.q.push([t + this.tpd, o, e]); if (this.q.length > 8) this.q.shift(); ch = true; }
      }
    }
    const eps = 1e-15 + t * 1e-13;
    while (this.q.length && this.q[0][0] <= t + eps) { const [, o, e] = this.q.shift()!; ch = this.apply(t, o, e, false) || ch; }
    // digital.rs Chip's accept: an output transition is an Edge ramp (go), C1 continuous, and a pushed delay-queue entry
    // only says when the output will move: engine.rs treats every such change as smooth and keeps the step history
    if (ch) { this.changed = true; this.smooth = true; }
  }
  save() { return { lv: this.lv, o: this.outNow, e: this.oeNow, q: this.q.map(x => x.slice()) }; }
  restore(s: any) { if (s && typeof s.lv === 'number') { this.lv = s.lv; this.apply(0, s.o, s.e, true); this.q = (s.q ?? []).map((x: number[]) => x.slice()); } }
  snap() { return [this.save(), this.lvl.clone(), this.oe.clone()]; }
  unsnap(s: any) { this.restore(s[0]); this.lvl = s[1].clone(); this.oe = s[2].clone(); }
}

/* ------------------------------------------------------------ datasheet parameters of passives (0.6.1)
 * The same keys and numbers as crates/bs-engine/src/devices/passive_x.rs (docs/DEVICES.md): temperature coefficients,
 * a resistor's voltage coefficient, ESL and parallel capacitance, a capacitor's leakage and DC-bias curve, an inductor's
 * SRF, parallel R and saturation curve. A part that sets none of them keeps the plain models above. */
/** 1 + tc1 dT + tc2 dT^2 when the part sets a temperature coefficient, else 1 */
function tcFactor(sp: Record<string, any>): number {
  const t1 = Number(sp.tc1) || 0, t2 = Number(sp.tc2) || 0;
  if (!t1 && !t2) return 1;
  const dt = (sp.temp !== undefined && sp.temp !== '' ? Number(sp.temp) : 27) - (sp.tnom !== undefined && sp.tnom !== '' ? Number(sp.tnom) : 27);
  return 1 + t1 * dt + t2 * dt * dt;
}
const posNum = (sp: Record<string, any>, k: string) => { const v = Number(sp?.[k]); return isFinite(v) && v > 0 ? v : 0; };
const anyNum = (sp: Record<string, any>, k: string) => { const v = Number(sp?.[k]); return isFinite(v) ? v : 0; };
/** a stored [[x, y], ...] curve: finite pairs sorted by x (devices/curve.rs `points`) */
function pcurveOf(sp: Record<string, any>, k: string): [number, number][] {
  const a = sp?.[k];
  if (!Array.isArray(a)) return [];
  const v = a.filter((q: any) => Array.isArray(q) && isFinite(Number(q[0])) && isFinite(Number(q[1]))).map((q: any) => [Number(q[0]), Number(q[1])] as [number, number]).sort((x, y) => x[0] - y[0]);
  return v.filter((q, i) => i === v.length - 1 || v[i + 1][0] !== q[0]);
}
function pcurveAt(c: [number, number][], x: number): number {
  const n = c.length;
  if (x <= c[0][0]) return c[0][1];
  if (x >= c[n - 1][0]) return c[n - 1][1];
  let k = 1;
  while (c[k][0] < x) k++;
  const [x0, y0] = c[k - 1], [x1, y1] = c[k];
  return y0 + (x - x0) / (x1 - x0) * (y1 - y0);
}
/** The small-signal ratio law of devices/passive_x.rs `Ratio`: the stored curve, else the closed forms of DEVICES_EXT B1
 *  (ceramic `dc_bias` with `vrated`, inductor `isat`). `at(a)` is the ratio at |v| or |i|, `int(a)` its integral from 0. */
type Law = { at: (a: number) => number; int: (a: number) => number } | null;
const curveLaw = (c: [number, number][]): Law => (c.length ? { at: (a: number) => pcurveAt(c, a), int: (a: number) => curveInt(c, a) } : null);
function capLaw(sp: Record<string, any>): Law {
  const cv = curveLaw(pcurveOf(sp, 'cbias'));
  if (cv) return cv;
  const k = Math.min(posNum(sp, 'dc_bias'), 0.95), vr = sp.vrated !== undefined && sp.vrated !== '' ? posNum(sp, 'vrated') : 50;
  if (!(k > 0 && vr > 0)) return null;
  return {
    at: (a: number) => { const u = Math.min(a, vr) / vr; return 1 - k * u * u; },
    int: (a: number) => { const u = Math.min(a, vr); return u - k * u * u * u / (3 * vr * vr) + (1 - k) * (a - u); },
  };
}
function indLaw(sp: Record<string, any>): Law {
  const cv = curveLaw(pcurveOf(sp, 'lisat'));
  if (cv) return cv;
  const s = posNum(sp, 'isat');
  if (!(s > 0 && isFinite(s))) return null;
  return { at: (a: number) => 1 / (1 + (a / s) * (a / s)), int: (a: number) => s * Math.atan(a / s) };
}
/** passive_x.rs `cap_value`: a trimmer with `cmax` is cmin + pos (cmax - cmin), pos 0.5 and clamped to 0..1, else `c` */
function capValue(part: BscPart, c: number): number {
  const sp = part.p ?? {};
  if (part.variant === 'trimmer' && sp.cmax !== undefined && sp.cmax !== '') {
    const lo = Number(sp.cmin) || 0, hi = Number(sp.cmax), ps = sp.pos !== undefined && sp.pos !== '' ? Math.min(1, Math.max(0, Number(sp.pos))) : 0.5;
    const v = lo + ps * (hi - lo);
    if (v > 0 && isFinite(v)) return v;
  }
  return c;
}
/** integral of the curve from 0 to x (x >= 0; flat beyond the ends) */
function curveInt(c: [number, number][], x: number): number {
  if (x <= 0) return 0;
  const prim = (u: number) => {
    const [x0, y0] = c[0];
    if (u <= x0) return y0 * (u - x0);
    let acc = 0;
    for (let k = 1; k < c.length; k++) {
      const [xa, ya] = c[k - 1], [xb, yb] = c[k];
      if (u <= xa) break;
      const hi = Math.min(u, xb), yhi = ya + (yb - ya) * (hi - xa) / (xb - xa);
      acc += 0.5 * (ya + yhi) * (hi - xa);
    }
    const [xl, yl] = c[c.length - 1];
    return u > xl ? acc + yl * (u - xl) : acc;
  };
  return prim(x) - prim(0);
}
/** the integration state of a coil: current and voltage of the last step */
class JCoil {
  /** i2: the current one accepted point before i (Gear-2) */
  i = 0; v = 0; i2 = 0;
  k(c: Ctx, L: number) { return ag0(c) * L; }
  stampA(c: Ctx, a: number, b: number, br: number, L: number) {
    at(c, row(a), br, 1); at(c, row(b), br, -1); at(c, br, row(a), 1); at(c, br, row(b), -1); at(c, br, br, -this.k(c, L));
  }
  // V(a) - V(b) - ag0 L i = hist of the flux L i
  stampZ(c: Ctx, br: number, L: number) { c.z[br] += qhist(c, L * this.i, L * this.i2, this.v); }
  accept(c: Ctx, a: number, b: number, br: number) { this.v = nv(c, a) - nv(c, b); this.i2 = this.i; this.i = c.x[br]; }
  /** the flux L i and the voltage across the coil, recorded as an integration state */
  rec(c: Ctx, o: LteRec, a: number, b: number, br: number, L: number) { recState(c, o, L * (c.dc ? this.i : c.x[br]), nv(c, a) - nv(c, b), true); }
}
/** a capacitor with charge q(v): state is the last voltage and current (an edit of C keeps the voltage) */
export class JCapState {
  /** q2: the charge one accepted point before the last (Gear-2; the last is the `qprev` its device passes, q(v)) */
  v = 0; i = 0; q2 = 0;
  k(c: Ctx) { return ag0(c); }
  /** history current of the Norton form i = k q(v) + hist */
  hist(c: Ctx, qprev: number) { return qhist(c, qprev, this.q2, this.i); }
  accept(c: Ctx, q: number, qprev: number, v: number) { this.i = ag0(c) * q + qhist(c, qprev, this.q2, this.i); this.q2 = qprev; this.v = v; }
  /** what accept(c, q, qprev, v) would store, recorded as an integration state (charge q, current dq/dt) */
  rec(c: Ctx, o: LteRec, q: number, qprev: number) { recState(c, o, c.dc ? qprev : q, ag0(c) * q + qhist(c, qprev, this.q2, this.i)); }
}

class ResX extends Dev {
  spec: ParamSpec = { r: { def: 1000, gt: 0 } };
  r = 1000; vc1 = 0; vc2 = 0; esl = 0; cp = 0; vr = 0;
  coil = new JCoil(); cps = new JCapState();
  setup() {
    const sp = this.part.p ?? {};
    this.r = Math.max(this.p.r * tcFactor(sp), 1e-9);
    this.vc1 = anyNum(sp, 'vc1'); this.vc2 = anyNum(sp, 'vc2');
    this.esl = posNum(sp, 'esl'); this.cp = posNum(sp, 'cp');
    this.nl = this.iter = !!(this.vc1 || this.vc2);
    this.nBranch = this.esl > 0 ? 1 : 0; this.nInternal = this.esl > 0 ? 1 : 0;
  }
  top() { return this.esl > 0 ? this.internal[0] : this.n[0]; }
  f(v: number): [number, number] {
    let s = 1 + this.vc1 * v + this.vc2 * v * v, ds = this.vc1 + 2 * this.vc2 * v;
    if (s < 1e-3) { s = 1e-3; ds = 0; }
    return [v / (this.r * s), (s - v * ds) / (this.r * s * s)];
  }
  stampA(c: Ctx) {
    if (this.esl > 0) this.coil.stampA(c, this.n[0], this.top(), this.br, this.esl);
    if (!this.nl) stG(c, this.top(), this.n[1], 1 / this.r);
    if (this.cp > 0) stG(c, this.n[0], this.n[1], this.cps.k(c) * this.cp);
  }
  stampNL(c: Ctx) { const [i, g] = this.f(this.vr); stG(c, this.top(), this.n[1], g); stI(c, this.top(), this.n[1], i - g * this.vr); }
  stampZ(c: Ctx) {
    if (this.esl > 0) this.coil.stampZ(c, this.br, this.esl);
    if (this.cp > 0) stI(c, this.n[0], this.n[1], this.cps.hist(c, this.cp * this.cps.v));
  }
  update(c: Ctx) {
    const vn = nv(c, this.top()) - nv(c, this.n[1]);
    const d = Math.abs(vn - this.vr);
    this.vr = vn;
    return d > 1e-6 + 1e-4 * Math.abs(vn) ? d : 0;
  }
  accept(c: Ctx) {
    const vr = nv(c, this.top()) - nv(c, this.n[1]);
    let i = this.esl > 0 ? c.x[this.br] : this.f(vr)[0];
    if (this.esl > 0) this.coil.accept(c, this.n[0], this.top(), this.br);
    if (this.cp > 0) { const v = nv(c, this.n[0]) - nv(c, this.n[1]); this.cps.accept(c, this.cp * v, this.cp * this.cps.v, v); i += this.cps.i; }
    this.pinI[0] = i; this.pinI[1] = -i;
  }
  lte(c: Ctx, o: LteRec) {
    if (this.esl > 0) this.coil.rec(c, o, this.n[0], this.top(), this.br, this.esl);
    if (this.cp > 0) this.cps.rec(c, o, this.cp * (nv(c, this.n[0]) - nv(c, this.n[1])), this.cp * this.cps.v);
  }
  save() { return [this.coil.i, this.coil.v, this.cps.v, this.cps.i, this.vr]; }
  restore(s: any) { if (Array.isArray(s)) { [this.coil.i, this.coil.v, this.cps.v, this.cps.i, this.vr] = s; } }
}

class CapX extends Dev {
  spec: ParamSpec = { c: { def: 1e-6, gt: 0 }, ic: { def: undefined }, esr: { def: 0, min: 0 } };
  C = 1e-6; esl = 0; rleak = 0; bias: Law = null; vi = 0;
  coil = new JCoil(); st = new JCapState();
  seeded = false;
  setup() {
    const sp = this.part.p ?? {};
    this.C = capValue(this.part, this.p.c) * tcFactor(sp);
    this.esl = posNum(sp, 'esl'); this.rleak = posNum(sp, 'rleak'); this.bias = capLaw(sp);
    this.nl = this.iter = this.bias !== null;
    const esr = this.p.esr > 0 ? 1 : 0;
    this.nInternal = (this.esl > 0 ? 1 : 0) + esr;
    this.nBranch = this.esl > 0 ? 1 : 0;
    if (!this.seeded && typeof this.p.ic === 'number') this.st.v = this.p.ic;
    this.seeded = true;
  }
  /** nodes: pin a - ESL - ESR - (C || Rleak) - pin b */
  afterL() { return this.esl > 0 ? this.internal[0] : this.n[0]; }
  top() { return this.p.esr > 0 ? this.internal[this.esl > 0 ? 1 : 0] : this.afterL(); }
  qc(v: number): [number, number] {
    if (!this.bias) return [this.C * v, this.C];
    return [this.C * Math.sign(v || 1) * this.bias.int(Math.abs(v)), this.C * this.bias.at(Math.abs(v))];
  }
  stampA(c: Ctx) {
    if (this.esl > 0) this.coil.stampA(c, this.n[0], this.afterL(), this.br, this.esl);
    if (this.p.esr > 0) stG(c, this.afterL(), this.top(), 1 / this.p.esr);
    if (this.rleak > 0) stG(c, this.top(), this.n[1], 1 / this.rleak);
    if (!this.nl) stG(c, this.top(), this.n[1], this.st.k(c) * this.C);
  }
  stampNL(c: Ctx) {
    const v0 = this.vi, [q0, c0] = this.qc(v0), k = this.st.k(c);
    stG(c, this.top(), this.n[1], k * c0);
    stI(c, this.top(), this.n[1], k * (q0 - c0 * v0) + this.st.hist(c, this.qc(this.st.v)[0]));
  }
  stampZ(c: Ctx) {
    if (this.esl > 0) this.coil.stampZ(c, this.br, this.esl);
    if (!this.nl) stI(c, this.top(), this.n[1], this.st.hist(c, this.qc(this.st.v)[0]));
  }
  update(c: Ctx) {
    const vn = nv(c, this.top()) - nv(c, this.n[1]);
    const d = Math.abs(vn - this.vi);
    this.vi = vn;
    return d > 1e-6 + 1e-4 * Math.abs(vn) ? d : 0;
  }
  accept(c: Ctx) {
    const v = nv(c, this.top()) - nv(c, this.n[1]);
    this.st.accept(c, this.qc(v)[0], this.qc(this.st.v)[0], v);
    let i = this.st.i + (this.rleak > 0 ? v / this.rleak : 0);
    if (this.esl > 0) { this.coil.accept(c, this.n[0], this.afterL(), this.br); i = c.x[this.br]; }
    this.pinI[0] = i; this.pinI[1] = -i;
  }
  lte(c: Ctx, o: LteRec) {
    if (this.esl > 0) this.coil.rec(c, o, this.n[0], this.afterL(), this.br, this.esl);
    const v = nv(c, this.top()) - nv(c, this.n[1]);
    this.st.rec(c, o, this.qc(v)[0], this.qc(this.st.v)[0]);
  }
  save() { return [this.st.v, this.st.i, this.coil.i, this.coil.v, this.vi]; }
  restore(s: any) { if (Array.isArray(s)) { [this.st.v, this.st.i, this.coil.i, this.coil.v, this.vi] = s; } }
}

class IndX extends Dev {
  spec: ParamSpec = { l: { def: 1e-3, gt: 0 }, ic: { def: undefined }, dcr: { def: 0, min: 0 } };
  nBranch = 1;
  L = 1e-3; cp = 0; rp = Infinity; sat: Law = null; i0 = 0;
  iprev = 0; vL = 0; i2 = 0; cps = new JCapState(); seeded = false;
  setup() {
    const sp = this.part.p ?? {};
    this.L = this.p.l * tcFactor(sp);
    this.sat = indLaw(sp);
    this.cp = sp.cp !== undefined && sp.cp !== '' ? posNum(sp, 'cp') : (posNum(sp, 'srf') > 0 ? 1 / (this.p.l * (2 * Math.PI * posNum(sp, 'srf')) ** 2) : 0);
    const rp = Number(sp.rp);
    this.rp = isFinite(rp) && rp > 0 ? rp : Infinity;
    this.nl = this.iter = this.sat !== null;
    if (!this.seeded && typeof this.p.ic === 'number') this.iprev = this.p.ic;
    this.seeded = true;
  }
  fl(i: number): [number, number] {
    if (!this.sat) return [this.L * i, this.L];
    return [this.L * Math.sign(i || 1) * this.sat.int(Math.abs(i)), this.L * this.sat.at(Math.abs(i))];
  }
  kk(c: Ctx) { return ag0(c); }
  stampA(c: Ctx) {
    const a = row(this.n[0]), b = row(this.n[1]), r = this.br;
    at(c, a, r, 1); at(c, b, r, -1); at(c, r, a, 1); at(c, r, b, -1);
    at(c, r, r, -this.p.dcr);
    if (!this.nl) at(c, r, r, -this.kk(c) * this.L);
    if (this.cp > 0) stG(c, this.n[0], this.n[1], this.cps.k(c) * this.cp);
    if (isFinite(this.rp)) stG(c, this.n[0], this.n[1], 1 / this.rp);
  }
  hist(c: Ctx) { return qhist(c, this.fl(this.iprev)[0], this.fl(this.i2)[0], this.vL); }
  stampNL(c: Ctx) {
    const i0 = this.i0, [f0, ld] = this.fl(i0), k = this.kk(c);
    at(c, this.br, this.br, -k * ld);
    c.z[this.br] += k * (f0 - ld * i0) + this.hist(c);
  }
  stampZ(c: Ctx) {
    if (!this.nl) c.z[this.br] += this.hist(c);
    if (this.cp > 0) stI(c, this.n[0], this.n[1], this.cps.hist(c, this.cp * this.cps.v));
  }
  update(c: Ctx) {
    const i = c.x[this.br], d = Math.abs(i - this.i0);
    this.i0 = i;
    return d > 1e-9 + 1e-4 * Math.abs(i) ? d : 0;
  }
  accept(c: Ctx) {
    const i = c.x[this.br], v = nv(c, this.n[0]) - nv(c, this.n[1]);
    this.vL = v - this.p.dcr * i; this.i2 = this.iprev; this.iprev = i; this.i0 = i;
    let it = i;
    if (this.cp > 0) { this.cps.accept(c, this.cp * v, this.cp * this.cps.v, v); it += this.cps.i; }
    if (isFinite(this.rp)) it += v / this.rp;
    this.pinI[0] = it; this.pinI[1] = -it;
  }
  lte(c: Ctx, o: LteRec) {
    const i = c.dc ? this.iprev : c.x[this.br], v = nv(c, this.n[0]) - nv(c, this.n[1]);
    recState(c, o, this.fl(i)[0], v - this.p.dcr * i, true);
    if (this.cp > 0) this.cps.rec(c, o, this.cp * v, this.cp * this.cps.v);
  }
  save() { return [this.iprev, this.vL, this.cps.v, this.cps.i, this.i0]; }
  restore(s: any) { if (Array.isArray(s)) { [this.iprev, this.vL, this.cps.v, this.cps.i, this.i0] = s; } }
}

/* ------------------------------------------------------------ transmission line (tline.rs, the ideal lossless line)
 * tline (A+, A-, B+, B-), variant ideal without losses: one lossless section, the exact Branin / method-of-characteristics
 * model of tline.rs (ngspice's T element): v1 - z0 i1 = w2(t - td), v2 - z0 i2 = w1(t - td) with w = v + z0 i, two branch
 * currents, the incoming waves interpolated from the history of accepted points; at DC v1 = v2 and i1 = -i2. A slope change
 * of an outgoing wave schedules a breakpoint one delay later, the step is limited to the delay while waves travel, and a
 * step longer than the delay (an idle line) interpolates towards the unknown present wave. The references A- and B- are
 * tied by rref (1 mOhm). A line with losses (r, g) or a geometry variant is not in this engine (E_MODEL). */
const TD_WIRE = 1e-12;
const TL_MAX_BPS = 20000;
class TlHist {
  buf: [number, number, number][] = [];
  bps: number[] = [];
  tActive = -Infinity;
  constructor(public td: number, public scale: number) {}
  tail() { return this.buf.length ? this.buf[this.buf.length - 1] : null; }
  active(t: number) { return this.td >= TD_WIRE && t - this.tActive < 4 * this.scale; }
  seed(t: number, w0: number, w1: number) { this.buf = [[t, w0, w1]]; this.bps = []; this.tActive = -Infinity; }
  at(t: number): [number, number] {
    const b = this.buf, n = b.length;
    if (n === 0) return [0, 0];
    if (t <= b[0][0]) return [b[0][1], b[0][2]];
    if (t >= b[n - 1][0]) return [b[n - 1][1], b[n - 1][2]];
    let lo = 0, hi = n;
    while (lo < hi) { const m = (lo + hi) >> 1; if (b[m][0] <= t) lo = m + 1; else hi = m; }
    const [t0, a0, c0] = b[lo - 1], [t1, a1, c1] = b[lo], a = (t - t0) / (t1 - t0);
    return [a0 + a * (a1 - a0), c0 + a * (c1 - c0)];
  }
  push(t: number, w0: number, w1: number) {
    const b = this.buf;
    const last = b[b.length - 1];
    if (last && t <= last[0]) { b[b.length - 1] = [last[0], w0, w1]; return; }
    b.push([t, w0, w1]);
    const n = b.length, w = [w0, w1];
    if (n >= 2) {
      // activity: the change over one line delay at the present rate is above 0.1 %
      const p = b[n - 2];
      for (let k = 0; k < 2; k++) if (Math.abs(w[k] - p[1 + k]) / (t - p[0]) * this.scale > 1e-3 * (Math.max(Math.abs(w[k]), Math.abs(p[1 + k])) + 1e-3)) { this.tActive = t; break; }
    }
    if (n >= 3) {
      const [t0, ...q0] = b[n - 3], [t1, ...q1] = b[n - 2], [t2, ...q2] = b[n - 1];
      // a corner: the slope changes by more than 20 % and the kink is visible over the longer of the two steps
      const hmax = Math.max(t2 - t1, t1 - t0);
      let corner = false;
      for (let k = 0; k < 2 && !corner; k++) {
        const s1 = (q1[k] - q0[k]) / (t1 - t0), s2 = (q2[k] - q1[k]) / (t2 - t1), ds = Math.abs(s2 - s1);
        const mag = Math.max(Math.abs(q0[k]), Math.abs(q1[k]), Math.abs(q2[k]));
        corner = ds > 0.2 * Math.max(Math.abs(s1), Math.abs(s2)) && ds * hmax > 1e-4 * mag + 1e-6;
      }
      const bp = t1 + this.td;
      if (corner && this.td >= TD_WIRE && bp > t2 * (1 + 1e-12) + 1e-18 && this.bps.length < TL_MAX_BPS && (!this.bps.length || bp > this.bps[this.bps.length - 1])) this.bps.push(bp);
    }
    // queries from now on are at t' - td with t' > t
    const tq = t - this.td;
    let drop = 0;
    while (b.length - drop > 3 && b[drop + 1][0] <= tq) drop++;
    if (drop) b.splice(0, drop);
    let k = 0;
    while (k < this.bps.length && this.bps[k] <= t) k++;
    if (k) this.bps.splice(0, k);
  }
  nextBp(t: number) { for (const x of this.bps) if (x > t) return x; return Infinity; }
}
class TLine extends Dev {
  // len 1 m and z0 50 Ohm when not given (DEVICES_EXT.md, tline_geom.rs defaults for ideal): the JS line was left open
  // without them while the WASM engine ran the default line (the 1.6 parity run)
  spec: ParamSpec = { len: { def: 1 }, z0: { def: 50 }, td: { def: 0, min: 0 }, vf: { def: 0.66 }, r: { def: 0, min: 0 }, g: { def: 0, min: 0 }, rref: { def: 1e-3, min: 0 } };
  perStep = true;
  ok = false; z0 = 50; td = 1e-9;
  hist = new TlHist(1e-9, 1e-9);
  setup() {
    const v = this.part.variant ?? 'ideal', p = this.p;
    this.ok = false; this.nBranch = 0; this.open = true;
    if (v !== 'ideal' || p.r > 0 || p.g > 0 || Number(this.part.p?.nseg) > 1) {
      this.loadDiags = [{ code: 'E_MODEL', message: `The JS live engine has no model for a ${v === 'ideal' ? 'lossy' : v} transmission line (${this.id}), so it is left open.`, fix: 'Use the WASM engine or Simulate for this part type.', severity: 'warning' }];
      return;
    }
    const len = Number(p.len), z0 = Number(p.z0);
    if (!(len > 0) || !(z0 > 0)) return; // the WASM engine refuses it (E_PARAM in Rust): left open here
    const vel = p.td > 0 ? len / p.td : Math.min(1, Math.max(1e-3, Number(p.vf) || 0.66)) * 299792458;
    const td = len / vel;
    if (!(td > 0) || !isFinite(td)) return;
    this.ok = true; this.z0 = z0; this.nBranch = 2; this.open = false;
    if (this.td !== td) { this.td = td; const b = this.hist; this.hist = new TlHist(td, td); this.hist.buf = b.buf; this.hist.bps = []; this.hist.tActive = b.tActive; }
  }
  waves(c: Ctx): [number, number] {
    const [ap, am, bp, bm] = this.n, i1 = c.x[this.br], i2 = c.x[this.br + 1];
    return [nv(c, ap) - nv(c, am) + this.z0 * i1, nv(c, bp) - nv(c, bm) + this.z0 * i2];
  }
  /** the delayed wave lies inside this step (a step longer than the delay): its weight on the unknown present wave */
  interp(c: Ctx): number | null {
    const tl = this.hist.tail(), tq = c.t - this.hist.td;
    if (tl && tq > tl[0] && c.t > tl[0]) return Math.min(1, Math.max(0, (tq - tl[0]) / (c.t - tl[0])));
    return null;
  }
  stampA(c: Ctx) {
    if (!this.ok) return;
    // a start without a DC point (at rest): the history starts from the present waves, as tline.rs seeds it at the first DC load
    if (!this.hist.buf.length) { const [w0, w1] = this.waves(c); this.hist.seed(c.tp ?? c.t, w0, w1); }
    const [ap, am, bp, bm] = this.n.map(row), b1 = this.br, b2 = this.br + 1, z = this.z0;
    // KCL: i1 into A+ out of A-, i2 into B+ out of B-
    at(c, ap, b1, 1); at(c, am, b1, -1); at(c, bp, b2, 1); at(c, bm, b2, -1);
    if (this.p.rref > 0) stG(c, this.n[1], this.n[3], 1 / this.p.rref);
    if (c.dc) {
      // v1 - v2 = 0, i1 + i2 = 0
      at(c, b1, ap, 1); at(c, b1, am, -1); at(c, b1, bp, -1); at(c, b1, bm, 1); at(c, b2, b1, 1); at(c, b2, b2, 1);
      return;
    }
    at(c, b1, ap, 1); at(c, b1, am, -1); at(c, b1, b1, -z); at(c, b2, bp, 1); at(c, b2, bm, -1); at(c, b2, b2, -z);
    const a = this.interp(c);
    if (a !== null) {
      // E1 = (1 - a) w2(tail) + a w2(t), E2 = (1 - a) w1(tail) + a w1(t), moved to the left side
      at(c, b1, bp, -a); at(c, b1, bm, a); at(c, b1, b2, -a * z); at(c, b2, ap, -a); at(c, b2, am, a); at(c, b2, b1, -a * z);
    }
  }
  stampZ(c: Ctx) {
    if (!this.ok || c.dc) return;
    const a = this.interp(c);
    if (a !== null) { const tl = this.hist.tail()!; c.z[this.br] += (1 - a) * tl[2]; c.z[this.br + 1] += (1 - a) * tl[1]; return; }
    const w = this.hist.at(c.t - this.hist.td);
    c.z[this.br] += w[1]; c.z[this.br + 1] += w[0];
  }
  accept(c: Ctx) {
    if (!this.ok) { this.pinI = [0, 0, 0, 0]; return; }
    const [w0, w1] = this.waves(c);
    if (c.dc || !this.hist.buf.length) this.hist.seed(c.t, w0, w1); else this.hist.push(c.t, w0, w1);
    this.lastT = c.t;
    const i1 = c.x[this.br], i2 = c.x[this.br + 1], ir = this.p.rref > 0 ? (nv(c, this.n[1]) - nv(c, this.n[3])) / this.p.rref : 0;
    this.pinI = [i1, -i1 + ir, i2, -i2 - ir];
  }
  nextBreakpoint(t: number) { return this.ok ? this.hist.nextBp(t) : Infinity; }
  /** tline.rs step_limit: the delay while waves travel, nothing for an idle line */
  maxStep() { return this.ok && this.hist.active(this.lastT) ? Math.max(this.hist.td, TD_WIRE) : Infinity; }
  lastT = 0;
  save() { return { b: this.hist.buf.map(x => x.slice()), bps: this.hist.bps.slice(), ta: this.hist.tActive, sc: this.hist.scale }; }
  /** tline.rs give_state: the history of a line of as many sections (one here: j6/tline.ts's state of a one-section line
   *  too, the ideal and the lossy line being one model there), with this line's delay and the old line's activity scale */
  restore(s: any) {
    const h = s && Array.isArray(s.h) ? (s.h.length === 1 ? s.h[0] : null) : s;
    if (h && Array.isArray(h.b)) { this.hist.buf = h.b.map((x: number[]) => x.slice()); this.hist.bps = h.bps.slice(); this.hist.tActive = h.ta; if (typeof h.sc === 'number') this.hist.scale = h.sc; }
  }
}

/* ------------------------------------------------------------ ldo with real pins (power.rs Ldo) */
/** common.rs FdLim: a forward-difference block whose selected voltage differences (node, reference) move by at most dv0
 *  per Newton iteration, bracketed (an iterate Newton leaves upwards is a lower bound, downwards an upper one; once both
 *  exist the midpoint is taken). The brackets and the last point carry over between solves, as in the Rust block; they
 *  start over at load. Returns the limited voltages; `limited` says whether this iteration limited one (noncon). */
export class JFdLim {
  last: number[]; lo: number[]; hi: number[]; limited = false;
  constructor(public lim: [number, number][], public dv0: number) { this.last = lim.map(() => NaN); this.lo = lim.map(() => -Infinity); this.hi = lim.map(() => Infinity); }
  reset() { this.last.fill(NaN); this.lo.fill(-Infinity); this.hi.fill(Infinity); }
  apply(v: number[]) {
    this.limited = false;
    this.lim.forEach(([a, r], k) => {
      const d = v[a] - v[r], last = this.last[k];
      let dl = d;
      if (Number.isFinite(last)) {
        const step = d - last, inside = d > this.lo[k] && d < this.hi[k];
        if (Math.abs(step) > this.dv0 || !inside) {
          if (step > 0) this.lo[k] = Math.max(this.lo[k], last); else this.hi[k] = Math.min(this.hi[k], last);
          dl = Number.isFinite(this.lo[k]) && Number.isFinite(this.hi[k]) ? 0.5 * (this.lo[k] + this.hi[k]) : last + Math.sign(step) * this.dv0;
          if (this.hi[k] - this.lo[k] < 1e-9) { this.lo[k] = -Infinity; this.hi[k] = Infinity; }
          this.limited = true;
        } else { this.lo[k] = -Infinity; this.hi[k] = Infinity; }
      }
      v[a] = v[r] + dl;
      this.last[k] = dl;
    });
  }
}
/** ext/common.rs FdLim::settled: whether a block's currents at the solution `v` are those of the last linearisation point
 *  `v0`, within 0.1 % and `abs` A (the node voltages alone leave the current of a stiff output microamperes off). */
export function fdSettled(v: number[], v0: number[], abs: number, f: (v: number[], i: number[]) => void): boolean {
  const a = new Array(v.length).fill(0), b = new Array(v.length).fill(0);
  f(v, a); f(v0, b);
  return a.every((x, k) => Math.abs(x - b[k]) <= 1e-3 * Math.max(Math.abs(x), Math.abs(b[k])) + abs);
}
const LDO_PINS: Record<string, string[]> = {
  fixed3: ['IN', 'GND', 'OUT'], adj3: ['ADJ', 'OUT', 'IN'], en5: ['IN', 'GND', 'EN', 'NC', 'OUT'], en_pg: ['IN', 'OUT', 'EN', 'PG', 'GND'],
  neg3: ['GND', 'IN', 'OUT'], ams1117: ['GND', 'OUT', 'IN'], adj5: ['EN', 'IN', 'GND', 'OUT', 'ADJ'],
};
const smoothstep01 = (x: number) => { const u = Math.min(1, Math.max(0, x)); return u * u * (3 - 2 * u); };
class Ldo extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true;
  ok = false;
  // power.rs LdoP
  P: any = {};
  /** block pin of IN, OUT, REF (GND or ADJ), EN, PG / ADJ (adj5), -1 when the variant has none */
  pins: number[] = [];
  nc = -1;
  fd = new JFdLim([[1, 2], [0, 2]], 1);
  lv: number[] = [];
  /** psrr low-pass of the input, the value the last solve used, soft start */
  lpIn = NaN; tOn = -Infinity; wasOn = false; tss = 0;
  cap1 = new JCapState(); cap2 = new JCapState();
  init(): string[] {
    const sp = this.part.p ?? {}, errs: string[] = [];
    const num = (k: string, d: number) => { const v = sp[k]; if (v === undefined || v === null || v === '') return d; const f = Number(v); if (!isFinite(f)) { errs.push(`${this.id}: ${k} = ${JSON.stringify(v)} is not a number.`); return d; } return f; };
    const has = (k: string) => sp[k] !== undefined && sp[k] !== null && sp[k] !== '';
    const varr = this.part.variant ?? 'fixed3';
    const names = LDO_PINS[varr];
    this.ok = !!names;
    if (!names) { this.loadDiags = [{ code: 'E_MODEL', message: `The JS live engine has no model for ldo variant "${varr}" (${this.id}), so it is left open.`, fix: 'Use the WASM engine or Simulate for this part type.', severity: 'warning' }]; this.open = true; return errs; }
    const ix = (s: string) => names.indexOf(s);
    const adj = varr === 'adj3', gadj = varr === 'adj5';
    this.pins = [ix('IN'), ix('OUT'), adj ? ix('ADJ') : ix('GND'), ix('EN'), gadj ? ix('ADJ') : ix('PG')];
    this.nc = ix('NC') < this.n.length ? ix('NC') : -1;
    const ilim = num('ilim', varr === 'ams1117' ? 1 : 0.6), vdo = num('vdo', varr === 'ams1117' || adj ? 1.2 : 0.3);
    // dropout at zero current (`vdo0`): pass element supplies I at headroom vdo0 + I (vdo - vdo0) / ilim (power.rs LdoP)
    const vdo0 = Math.max(0, num('vdo0', 0));
    const vset = Math.abs(num('vset', varr === 'neg3' ? 5 : 3.3)), rout = num('rout', 0.02);
    const tc = num('tc', 0), tc2 = num('tc2', 0), dT = num('temp', 25) - num('tnom', 25);
    let lp: any = null;
    if (has('fu') && !adj && !gadj) {
      const rol = Math.max(num('rol', 100), rout * 1.0001), a0 = Math.max(rol / rout - 1, 1e-3), fu = Math.max(num('fu', 1e6), 1);
      lp = { a0, fp1: fu / a0, fp2: Math.max(num('fp2', 10 * fu), 1), rol };
    }
    this.P = {
      vset, vref: num('vref', gadj ? 1.24 : 1.25), adj, gadj, gm: num('gm', 1e4), neg: varr === 'neg3' || num('neg', 0) > 0.5, hasEn: this.pins[3] >= 0, hasPg: this.pins[4] >= 0 && !gadj,
      venOn: num('ven_on', 1), rout, rdo: Math.max((vdo - vdo0) / ilim, 1e-3), vdo0, ilim, iq: num('iq', 50e-6), iadj: num('iadj', 50e-6), lnr: num('lnr', 0) * 1e-3,
      vinNom: num('vin_nom', vset + vdo + 1), tf: tc === 0 && tc2 === 0 ? 1 : 1 + 1e-6 * (tc * dT + tc2 * dT * dT),
      psrr: has('psrr_db') ? Math.pow(10, -num('psrr_db', 60) / 20) : null, ifold: has('ifold') ? Math.max(0, num('ifold', 0)) : null, lp,
      gdis: 1 / Math.max(num('rdis', 1e6), 1), gen: 1 / Math.max(num('ren', 1e6), 1), lnrDc: num('lnr_dc', 0) > 0.5 && has('psrr_db'), lowIq: has('rdis'),
      tauPsrr: 1 / (2 * Math.PI * Math.max(num('psrr_fc', 1 / (2 * Math.PI * 1e-3)), 1e-9)),
    };
    this.tss = Math.max(0, num('tss', 0));
    this.nInternal = lp ? 2 : 0;
    this.fd.reset();
    return errs;
  }
  /** the nets of IN, OUT, REF, EN, PG (0 when missing), then the loop's pole nodes */
  nodes(): number[] {
    const nd = this.pins.map(k => (k >= 0 && k < this.n.length ? this.n[k] : 0));
    if (this.P.lp) nd.push(this.internal[0], this.internal[1]);
    return nd;
  }
  /** the soft-start factor at time t (a DC solve is the steady state: 1) */
  ss(t: number, dc = false) { return this.tss > 0 && !dc ? Math.min(1, Math.max(0, (t - this.tOn) / this.tss)) : 1; }
  /** power.rs ldo_i: currents into [IN, OUT, REF, EN, PG (, pole1, pole2)] at v */
  cur(v: number[], i: FdOut, lpIn: number, ss: number) {
    const p = this.P, [vin0, vout0, vrefN, ven, vpg] = v, s = p.neg ? -1 : 1;
    const vin = s * vin0, vout = s * vout0, vr = s * vrefN;
    let target = p.adj || p.gadj ? p.vref : p.vset;
    if (p.tf !== 1) target *= p.tf;
    // lnr_dc: the line regulation acts on the averaged input (power.rs ldo_i)
    if (p.lnr !== 0) target += p.lnr * ((p.lnrDc && Number.isFinite(lpIn) ? lpIn : vin - vr) - p.vinNom);
    if (p.psrr !== null && Number.isFinite(lpIn)) target += p.psrr * ((vin - vr) - lpIn);
    // power good against the final regulated value, not the soft-start ramp (power.rs ldo_i)
    const pgTarget = target;
    if (ss !== 1) target *= ss;
    const ilim = p.ifold !== null && target > 0 ? p.ifold + (p.ilim - p.ifold) * Math.min(1, Math.max(0, (vout - vr) / target)) : p.ilim;
    const lpl = v.length > 5 ? p.lp : null;
    // the enable is a comparator: 1 mV wide (power.rs LDO_EN_W)
    const en = p.hasEn ? sigmoid((ven - vrefN - p.venOn) / 1e-3) : 1;
    const w = 1e-4 * ilim;
    // adj5: ADJ referenced to GND; a negative part's ADJ sits at -vref (power.rs ldo_i)
    const ireg = p.gadj ? p.gm * (target - s * (vpg - vrefN)) : lpl ? (s * (v[6] - vrefN) - (vout - vr)) / lpl.rol : (target - (vout - vr)) / p.rout;
    const ido = (vin - vout - p.vdo0) / p.rdo;
    const ipr = smin2(smin2(ireg, ido, w), ilim, w);
    const isink = Math.min(1e-3, 0.05 * p.ilim);
    const ovp = p.gadj ? 0 : 1e-2 * posW(vout - vr - target - 0.05, 0.01);
    const iq = p.iq * (posW(vin - vr, 0.2) - posW(vin - vr - 1, 0.2));
    const ipd = p.gdis * (vout - vr);
    const wsp = 0.01 * isink;
    let ip: number, isrc: number, isnk: number;
    if (p.adj) {
      const s1 = en * smax2(ipr, -isink, 0.1 * isink);
      const src = s1 * sigmoid(s1 / wsp);
      const snk = en * (isink * smoothstep01((vout - vr - target) / 0.02) + ovp);
      ip = src - snk; isrc = src; isnk = 0 - snk;
    } else {
      ip = en * (smax2(ipr, -isink, 0.1 * isink) - ovp);
      isrc = p.lowIq ? ip * smoothstep01(1 + ip / wsp) : ip * sigmoid(ip / wsp); isnk = ip - isrc;
    }
    i[0] = s * (isrc + iq);
    i[1] = -s * ip + s * ipd;
    i[2] = -s * iq + s * isnk - s * ipd;
    if (p.adj) {
      const iadj = p.iadj * sigmoid((vin - vr) / 0.2);
      i[1] = -s * ip + s * ipd - s * iq + s * iadj;
      i[2] = -s * iadj + s * isnk - s * ipd;
    }
    i[3] = 0;
    if (p.gadj) { i[4] = 1e-9 * (vpg - vrefN); i[2] -= i[4]; }
    else if (p.hasPg) { const good = sigmoid(((vout - vr) - 0.92 * pgTarget) / 0.01), g = (1 - good) / 50 + 1e-9; i[4] = g * (vpg - vrefN); i[2] -= i[4]; }
    else i[4] = 0;
    if (lpl) {
      const u1 = s * (v[5] - vrefN), u2 = s * (v[6] - vrefN);
      const a = u1 - lpl.a0 * (target * (1 + 1 / lpl.a0) - (vout - vr)), b = u2 - u1;
      i[5] = s * a; i[6] = s * b; i[2] -= s * (a + b);
    }
  }
  stampA(c: Ctx) {
    if (!this.ok) return;
    const nd = this.nodes();
    if (this.P.hasEn) stG(c, nd[3], nd[2], this.P.gen);
    if (this.nc >= 0) stG(c, this.n[this.nc], nd[2], 1e-9);
    if (this.P.lp) { const tp = 2 * Math.PI; stG(c, nd[5], nd[2], this.cap1.k(c) / (tp * this.P.lp.fp1)); stG(c, nd[6], nd[2], this.cap2.k(c) / (tp * this.P.lp.fp2)); }
  }
  stampZ(c: Ctx) {
    if (!this.ok || !this.P.lp) return;
    const nd = this.nodes(), tp = 2 * Math.PI, c1 = 1 / (tp * this.P.lp.fp1), c2 = 1 / (tp * this.P.lp.fp2);
    stI(c, nd[5], nd[2], this.cap1.hist(c, c1 * this.cap1.v)); stI(c, nd[6], nd[2], this.cap2.hist(c, c2 * this.cap2.v));
  }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    const nd = this.nodes(), v = nd.map(k => nv(c, k));
    this.fd.apply(v);
    this.lv = v.slice();
    // a DC solve is the steady state (input low-pass = input): no ripple term
    const lp = c.dc ? NaN : this.lpIn, ss = this.ss(c.t, !!c.dc);
    // power.rs Ldo: FdLim::fine, the 1e-9 V difference step (the pass element turns over within 5 uV)
    fdStamp(c, nd, v, (vv, o) => this.cur(vv, o, lp, ss), 1e-9);
  }
  update(c: Ctx) {
    if (!this.ok) return 0;
    const d = fdMoved(c, this.nodes(), this.lv);
    if (this.fd.limited) return Math.max(d, 1);
    // power.rs Ldo::converged: the currents too, to 1 nA for a part that sets rdis, to 50 nA at another's operating point
    if (d === 0 && (this.P.lowIq || c.dc)) {
      const lp = c.dc ? NaN : this.lpIn, ss = this.ss(c.t, !!c.dc);
      if (!fdSettled(this.nodes().map(k => nv(c, k)), this.lv, this.P.lowIq ? 1e-9 : 5e-8, (v, o) => this.cur(v, o, lp, ss))) return 1;
    }
    return d;
  }
  accept(c: Ctx) {
    if (!this.ok) { this.pinI = this.n.map(() => 0); return; }
    const nd = this.nodes(), v = nd.map(k => nv(c, k)), i = new Array(nd.length).fill(0), s = this.P.neg ? -1 : 1;
    const vin = s * (v[0] - v[2]);
    this.cur(v, i, c.dc ? NaN : this.lpIn, this.ss(c.t, !!c.dc));
    // the soft start starts again at every power-up; while the input is down the target is 0 (power.rs Ldo::accept)
    if (this.tss > 0) { const up = vin >= 1; if (c.dc) this.tOn = up ? -Infinity : Infinity; else if (up && !this.wasOn) this.tOn = c.t; else if (!up) this.tOn = Infinity; this.wasOn = up; }
    if (this.P.psrr !== null) { if (c.dc || !Number.isFinite(this.lpIn)) this.lpIn = vin; else this.lpIn += (vin - this.lpIn) * Math.min(1, (c.t - (c.tp ?? c.t)) / this.P.tauPsrr); }
    if (this.P.lp) {
      const tp = 2 * Math.PI, c1 = 1 / (tp * this.P.lp.fp1), c2 = 1 / (tp * this.P.lp.fp2), u1 = v[5] - v[2], u2 = v[6] - v[2];
      this.cap1.accept(c, c1 * u1, c1 * this.cap1.v, u1); this.cap2.accept(c, c2 * u2, c2 * this.cap2.v, u2);
      // the pole nodes' current returns through REF inside the part (power.rs pin_currents)
      i[2] += i[5] + i[6];
    }
    const pin = this.n.map(() => 0);
    for (let k = 0; k < 5; k++) if (this.pins[k] >= 0 && this.pins[k] < pin.length) pin[this.pins[k]] += i[k];
    if (this.P.hasEn) { const ie = (v[3] - v[2]) * this.P.gen; pin[this.pins[3]] += ie; pin[this.pins[2]] -= ie; }
    if (this.nc >= 0) { const ie = (nv(c, this.n[this.nc]) - v[2]) * 1e-9; pin[this.nc] += ie; pin[this.pins[2]] -= ie; }
    this.pinI = pin;
  }
  lte(c: Ctx, o: LteRec) {
    if (!this.ok || !this.P.lp) return;
    const nd = this.nodes(), tp = 2 * Math.PI, c1 = 1 / (tp * this.P.lp.fp1), c2 = 1 / (tp * this.P.lp.fp2);
    this.cap1.rec(c, o, c1 * (nv(c, nd[5]) - nv(c, nd[2])), c1 * this.cap1.v); this.cap2.rec(c, o, c2 * (nv(c, nd[6]) - nv(c, nd[2])), c2 * this.cap2.v);
  }
  save() { return { lpIn: this.lpIn, tOn: this.tOn, wasOn: this.wasOn, c: [this.cap1.v, this.cap1.i, this.cap2.v, this.cap2.i], fd: [this.fd.last.slice(), this.fd.lo.slice(), this.fd.hi.slice()] }; }
  restore(s: any) {
    if (!s) return;
    this.lpIn = s.lpIn ?? NaN; this.tOn = s.tOn ?? -Infinity; this.wasOn = !!s.wasOn;
    if (Array.isArray(s.c)) [this.cap1.v, this.cap1.i, this.cap2.v, this.cap2.i] = s.c;
    if (Array.isArray(s.fd) && s.fd[0].length === this.fd.last.length) { this.fd.last = s.fd[0].slice(); this.fd.lo = s.fd[1].slice(); this.fd.hi = s.fd[2].slice(); }
  }
  // a turned-down step keeps the limiter as the solve left it (the Rust FdLim is not part of the step's state)
  snap() { const s: Record<string, unknown> = this.save(); delete s.fd; return s; }
  unsnap(s: any) { this.restore(s); }
}

/* ------------------------------------------------------------ dc motor (motors.rs DcMotor) */
/** dcmotor (+, -), variants brushed, fan, vibration, gear: the armature is R + L (a branch, its flux an integration state)
 *  with the back-EMF ke w; the rotor speed w is an internal unknown with J dw/dt + b w + T_load(w) = kt i (kt = ke, the
 *  charge J w an integration state). From the datasheet figures: R = v_rated / i_stall, ke = (v_rated - i_noload R) / w0,
 *  b = ke i_noload / w0, J = tau_mech (b + ke^2 / R); a Coulomb load t_load tanh(w / (0.01 w0)) and a fan's k w |w|. The
 *  commutation ripple (ripple > 0, which needs the rotor angle) is not in this engine (E_MODEL). */
class DcMotor extends Dev {
  spec: ParamSpec = {
    v_rated: { def: 12, gt: 0 }, rpm_noload: { def: 3000, gt: 0 }, i_stall: { def: 1, gt: 0 }, i_noload: { def: 0.05, min: 0 }, l: { def: 1e-3, min: 0 },
    tau_mech: { def: 0.05, gt: 0 }, t_load: { def: 0, min: 0 }, gear: { def: 1, gt: 0 }, ripple: { def: 0, min: 0, max: 0.3 }, segments: { def: 3 }, i_max: { def: undefined },
  };
  nBranch = 1; nInternal = 1;
  ok = true;
  R = 12; L = 1e-3; ke = 0; b = 0; J = 0; w0 = 1; gear = 1; tload = 0; fanK = 0; iMax = 2; stallT = 0; warned = false;
  coil = new JCoil(); rot = new JCapState();
  wo = 0;
  setup() {
    const p = this.p, sp = this.part.p ?? {}, v = this.part.variant;
    if (Number(p.ripple) > 0) {
      this.ok = false; this.open = true; this.nBranch = 0; this.nInternal = 0;
      this.loadDiags = [{ code: 'E_MODEL', message: `The JS live engine has no model for the commutation ripple of ${this.id} (dcmotor ripple), so it is left open.`, fix: 'Use the WASM engine or Simulate for this part type.', severity: 'warning' }];
      return;
    }
    const R = p.v_rated / p.i_stall, w0 = p.rpm_noload * 2 * Math.PI / 60, inl = p.i_noload;
    this.R = R; this.L = p.l; this.w0 = w0;
    this.ke = (p.v_rated - inl * R) / w0;
    // a fan's no-load torque is all air load (motors.rs DcMotor::build): it runs rpm_noload at i_noload at v_rated
    this.b = v === 'fan' ? 0 : this.ke * inl / w0;
    this.J = p.tau_mech * (this.b + this.ke * this.ke / R);
    this.gear = v === 'gear' || (sp.gear !== undefined && sp.gear !== null && sp.gear !== '') ? p.gear : 1;
    this.tload = p.t_load / this.gear;
    this.fanK = v === 'fan' ? this.ke * inl / (w0 * w0) : 0;
    this.iMax = p.i_max ?? 2 * p.i_stall;
    this.nl = this.iter = this.tload !== 0 || this.fanK !== 0;
  }
  get w() { return this.internal[0]; }
  stampA(c: Ctx) {
    if (!this.ok) return;
    const [a, b] = this.n, br = this.br, w = this.w;
    this.coil.stampA(c, a, b, br, this.L);
    // a tiny series resistance keeps an ideal coil well posed at DC (common.rs Coil)
    at(c, br, br, -Math.max(this.R, 1e-6));
    // back-EMF ke w in the armature row, torque kt i in the rotor row
    at(c, br, row(w), -this.ke);
    at(c, row(w), br, -this.ke);
    stG(c, w, 0, this.b + this.rot.k(c) * this.J);
  }
  stampZ(c: Ctx) {
    if (!this.ok) return;
    this.coil.stampZ(c, this.br, this.L);
    stI(c, this.w, 0, this.rot.hist(c, this.J * this.rot.v));
  }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    const om = nv(c, this.w), ws = 0.01 * this.w0;
    let tl = 0, dtl = 0;
    if (this.tload !== 0) { const th = Math.tanh(om / ws); tl = this.tload * th; dtl = this.tload * (1 - th * th) / ws; }
    const tf = this.fanK * om * Math.abs(om), dtf = 2 * this.fanK * Math.abs(om);
    stG(c, this.w, 0, dtl + dtf);
    stI(c, this.w, 0, tl + tf - (dtl + dtf) * om);
    this.wo = om;
  }
  update(c: Ctx) { const om = nv(c, this.w), d = Math.abs(om - this.wo); return d > 1e-6 + 1e-4 * Math.abs(om) ? d : 0; }
  accept(c: Ctx) {
    if (!this.ok) { this.pinI = [0, 0]; return; }
    const i = c.x[this.br], om = nv(c, this.w);
    // the coil's integration state holds the voltage across the inductance itself (without R i and the back-EMF)
    this.coil.i2 = this.coil.i; this.coil.i = i; this.coil.v = this.vL(c);
    this.vab = nv(c, this.n[0]) - nv(c, this.n[1]);
    const omPrev = this.rot.v;
    this.rot.accept(c, this.J * om, this.J * this.rot.v, om);
    this.pinI = [i, -i];
    // the shaft angle for the `angle` readout: the trapezoidal integral of the speed over accepted points (motors.rs)
    const h = c.t - (c.tp ?? c.t);
    if (!c.dc && h > 0) this.theta += 0.5 * (om + omPrev) * h;
    const rpm = om * 60 / (2 * Math.PI) / this.gear, dt = c.t - (c.tp ?? c.t);
    if (!c.dc && Math.abs(i) > 0.8 * this.p.i_stall && Math.abs(rpm) < 0.05 * this.w0 * 60 / (2 * Math.PI) / this.gear) this.stallT += dt; else this.stallT = 0;
    if (!this.warned && !c.dc && (this.stallT > 2 || Math.abs(i) > this.iMax)) {
      this.warned = true;
      this.events.push(Math.abs(i) > this.iMax ? `${this.id} current ${Math.abs(i).toPrecision(3)} A is above its rating i_max = ${this.iMax} A.` : `${this.id} is stalled for more than 2 s at ${Math.abs(i).toPrecision(3)} A.`);
    }
  }
  /** the voltage across the armature inductance: V(+) - V(-) - R i - ke w */
  vL(c: Ctx) { return nv(c, this.n[0]) - nv(c, this.n[1]) - Math.max(this.R, 1e-6) * c.x[this.br] - this.ke * nv(c, this.w); }
  vab = 0;
  lte(c: Ctx, o: LteRec) {
    if (!this.ok) return;
    recState(c, o, this.L * (c.dc ? this.coil.i : c.x[this.br]), this.vL(c), true);
    this.rot.rec(c, o, this.J * nv(c, this.w), this.J * this.rot.v);
  }
  theta = 0;
  save() { return [this.coil.i, this.coil.v, this.rot.v, this.rot.i, this.stallT, this.warned ? 1 : 0, this.wo, this.vab, this.theta]; }
  restore(s: any) { if (Array.isArray(s) && s.length >= 8) { [this.coil.i, this.coil.v, this.rot.v, this.rot.i, this.stallT] = s; this.warned = !!s[5]; this.wo = s[6]; this.vab = s[7]; if (s.length >= 9) this.theta = s[8]; } }
  extra() {
    if (!this.ok) return null;
    const w = this.rot.v, i = this.coil.i, torque = (this.ke * i - this.b * w) * this.gear, pMech = torque * w / this.gear, pEl = this.vab * i;
    return { rpm: w * 60 / (2 * Math.PI) / this.gear, torque, p_mech: pMech, eff: pEl > 1e-12 ? Math.min(1, Math.max(0, pMech / pEl)) : 0, angle: this.theta * 180 / Math.PI / this.gear, back_emf: this.ke * w };
  }
}

/* ------------------------------------------------------------ crystal and resonator (osc.rs Bvd) */
/** xtal (x1, x2 [, case1, case2]) and resonator (a, b or in, gnd, out): the Butterworth-Van Dyke model of osc.rs. The
 *  motional branch esr + Lm (a branch from a to an internal node) and Cm to b, the shunt C0 from a to b; fs = freq (1 + ppm
 *  1e-6) / (1 + cm / (2 (c0 + cl))), Lm = 1 / ((2 pi fs)^2 cm). A start-up kick, an EMF i0 Lm pi fs sin(pi t / th) in the
 *  motional branch during the first half period th = 0.5 / fs, gives the oscillator its start (a breakpoint at th); the
 *  step is at most 1 / (40 fs), and Lm and Cm use the trapezoidal rule tuned to fs (tunedDt, osc.rs tuned_ag0). The 4-pin crystal's case capacitors (ccase) and the 3-pin resonator's load capacitors
 *  (cl_int) each carry 1 nS. The drive level (esr i^2 over a period) is measured and warned above drive_max. */
class Bvd extends Dev {
  spec: ParamSpec = {};
  nBranch = 1; nInternal = 1;
  ok = true; a = 0; b = 0; bpin = 1; esr = 40; Lm = 1e-3; cmv = 7e-15; c0v = 3e-12; fs = 1e6; kick = 0; driveMax = 100e-6;
  extraDef: [number, number, number][] = [];
  cm = new JCapState(); c0 = new JCapState(); ex: JCapState[] = [];
  /** the motional current and the voltage across Lm at the last accepted point (Gear-2: i2) */
  iL = 0; vL = 0; i2 = 0;
  lastCross = -1; period = 0; accI2 = 0; pDrive = 0; iPrev = 0; warned = false;
  init(): string[] {
    const sp = this.part.p ?? {}, errs: string[] = [];
    const num = (k: string, d: number) => { const v = sp[k]; if (v === undefined || v === null || v === '') return d; const f = Number(v); if (!isFinite(f)) { errs.push(`${this.id}: ${k} = ${JSON.stringify(v)} is not a number.`); return d; } return f; };
    const xtal = this.part.type === 'xtal', v = this.part.variant;
    const [freq, esr, c0, cm, cl] = xtal ? [num('freq', 16e6), num('esr', 40), num('c0', 3e-12), num('cm', 7e-15), num('cl', 18e-12)]
      : [num('freq', 8e6), num('rm', 10), num('c0', 20e-12), num('cm', 2e-12), 0.5 * num('cl_int', 15e-12)];
    const ppm = xtal ? num('ppm', 0) : 0;
    for (const [k, x] of [['freq', freq], [xtal ? 'esr' : 'rm', esr], ['cm', cm]] as [string, number][]) if (!(x > 0)) errs.push(`${this.id}: ${k} = ${x} is invalid. Allowed range: ${k} > 0.`);
    if (errs.length) { this.ok = false; return errs; }
    // osc.rs cm_check: the motional capacitance is a small part of the shunt capacitance (cm < c0 + cl)
    if (!(cm < c0 + cl)) {
      const fmt = (x: number) => (x === 0 || (Math.abs(x) >= 1e-3 && Math.abs(x) < 1e6) ? String(Math.round(x * 1e9) / 1e9) : x.toExponential().replace('e+', 'e'));
      const both = xtal ? 'c0 + cl' : 'c0 + cl_int / 2';
      this.ok = false;
      this.loadDiags = [{ code: 'E_PARAM', message: `${this.id} (${this.part.type}) parameter cm = ${fmt(cm)} must be below ${both} = ${fmt(c0 + cl)}.`, fix: `Set ${this.id} cm below ${fmt(c0 + cl)}: a few fF for crystals, a few pF for ceramic resonators. Or raise c0 or ${xtal ? 'cl' : 'cl_int'}.`, severity: 'error' }];
      return errs;
    }
    this.ok = true; this.loadDiags = [];
    this.fs = freq * (1 + ppm * 1e-6) / (1 + cm / (2 * (c0 + cl)));
    this.Lm = 1 / ((2 * Math.PI * this.fs) ** 2 * cm);
    this.esr = esr; this.cmv = cm; this.c0v = c0;
    const three = !xtal && v !== '2pin';
    this.a = this.n[0]; this.b = three ? this.n[2] : this.n[1]; this.bpin = three ? 2 : 1;
    this.extraDef = [];
    if (xtal && v === '4pin') { const cc = num('ccase', 0.5e-12); this.extraDef.push([0, 2, cc], [1, 3, cc]); }
    if (three) { const ci = num('cl_int', 15e-12); this.extraDef.push([0, 1, ci], [2, 1, ci]); }
    while (this.ex.length < this.extraDef.length) this.ex.push(new JCapState());
    const i0 = num('i0', 0) > 0 ? num('i0', 0) : 1e-6;
    this.kick = i0 * this.Lm * Math.PI * this.fs;
    this.driveMax = num('drive_max', 100e-6);
    return errs;
  }
  get m() { return this.internal[0]; }
  /** the start-up EMF at time t (none at the DC point) */
  emf(c: Ctx) { const th = 0.5 / this.fs; return !c.dc && c.t > 0 && c.t < th ? this.kick * Math.sin(Math.PI * c.t / th) : 0; }
  /** f run with the step of osc.rs tuned_ag0: Lm and Cm use the trapezoidal rule tuned to fs (2/dt becomes w / tan(w dt / 2)) */
  tuned<T>(c: Ctx, f: () => T): T { const dt = c.dt; c.dt = tunedDt(c, 2 * Math.PI * this.fs); try { return f(); } finally { c.dt = dt; } }
  stampA(c: Ctx) {
    if (!this.ok) return;
    const a = row(this.a), m = row(this.m), br = this.br;
    at(c, a, br, 1); at(c, m, br, -1); at(c, br, a, 1); at(c, br, m, -1);
    this.tuned(c, () => { at(c, br, br, -(Math.max(this.esr, 1e-6) + ag0(c) * this.Lm)); stG(c, this.m, this.b, this.cm.k(c) * this.cmv); });
    stG(c, this.a, this.b, this.c0.k(c) * this.c0v);
    this.extraDef.forEach(([p, q, cv], k) => stG(c, this.n[p], this.n[q], this.ex[k].k(c) * cv + 1e-9));
  }
  stampZ(c: Ctx) {
    if (!this.ok) return;
    // V(a) - V(m) - esr i - (ag0 Lm i + hist) = emf
    this.tuned(c, () => { c.z[this.br] += qhist(c, this.Lm * this.iL, this.Lm * this.i2, this.vL); stI(c, this.m, this.b, this.cm.hist(c, this.cmv * this.cm.v)); });
    c.z[this.br] += this.emf(c);
    stI(c, this.a, this.b, this.c0.hist(c, this.c0v * this.c0.v));
    this.extraDef.forEach(([p, q, cv], k) => stI(c, this.n[p], this.n[q], this.ex[k].hist(c, cv * this.ex[k].v)));
  }
  /** the voltage across Lm at the solution: V(a) - V(m) - esr i - emf */
  vLm(c: Ctx) { return nv(c, this.a) - nv(c, this.m) - Math.max(this.esr, 1e-6) * c.x[this.br] - this.emf(c); }
  nextBreakpoint(t: number) { const th = 0.5 / this.fs; return this.ok && t < th ? th : Infinity; }
  maxStep() { return this.ok ? 1 / (40 * this.fs) : Infinity; }
  accept(c: Ctx) {
    if (!this.ok) { this.pinI = this.n.map(() => 0); return; }
    const i = c.x[this.br];
    const vm = nv(c, this.m) - nv(c, this.b), v0 = nv(c, this.a) - nv(c, this.b);
    this.vL = this.vLm(c); this.i2 = this.iL; this.iL = i;
    this.tuned(c, () => this.cm.accept(c, this.cmv * vm, this.cmv * this.cm.v, vm));
    this.c0.accept(c, this.c0v * v0, this.c0v * this.c0.v, v0);
    const pin = this.n.map(() => 0);
    pin[0] += i + this.c0.i; pin[this.bpin] -= i + this.c0.i;
    this.extraDef.forEach(([p, q, cv], k) => {
      const v = nv(c, this.n[p]) - nv(c, this.n[q]), s = this.ex[k];
      s.accept(c, cv * v, cv * s.v, v);
      const ie = s.i + 1e-9 * v; pin[p] += ie; pin[q] -= ie;
    });
    this.pinI = pin;
    if (c.dc) return;
    // osc.rs accept: the period from the rising zero crossings of the motional current, the drive level esr i^2 over it
    const h = c.t - (c.tp ?? c.t);
    this.accI2 += 0.5 * (i * i + this.iPrev * this.iPrev) * h;
    if (this.iPrev < 0 && i >= 0 && h > 0) {
      const tc = (c.tp ?? c.t) + h * (-this.iPrev) / (i - this.iPrev);
      if (this.lastCross > 0) {
        this.period = tc - this.lastCross;
        this.pDrive = this.esr * this.accI2 / this.period;
        if (!this.warned && this.pDrive > this.driveMax) { this.warned = true; this.events.push(`${this.id} drive level ${this.pDrive.toPrecision(3)} W is above its rating drive_max = ${this.driveMax} W.`); }
      }
      this.lastCross = tc; this.accI2 = 0;
    }
    this.iPrev = i;
  }
  lte(c: Ctx, o: LteRec) {
    if (!this.ok) return;
    recState(c, o, this.Lm * (c.dc ? this.iL : c.x[this.br]), this.vLm(c), true);
    this.tuned(c, () => this.cm.rec(c, o, this.cmv * (nv(c, this.m) - nv(c, this.b)), this.cmv * this.cm.v));
    this.c0.rec(c, o, this.c0v * (nv(c, this.a) - nv(c, this.b)), this.c0v * this.c0.v);
    this.extraDef.forEach(([p, q, cv], k) => this.ex[k].rec(c, o, cv * (nv(c, this.n[p]) - nv(c, this.n[q])), cv * this.ex[k].v));
  }
  save() { return { s: [this.iL, this.vL, this.i2, this.cm.v, this.cm.i, this.c0.v, this.c0.i], e: this.ex.map(x => [x.v, x.i]), m: [this.lastCross, this.period, this.accI2, this.pDrive, this.iPrev, this.warned ? 1 : 0] }; }
  restore(s: any) {
    if (!s || !Array.isArray(s.s)) return;
    [this.iL, this.vL, this.i2, this.cm.v, this.cm.i, this.c0.v, this.c0.i] = s.s;
    if (Array.isArray(s.e)) s.e.forEach((x: number[], k: number) => { if (this.ex[k]) [this.ex[k].v, this.ex[k].i] = x; });
    if (Array.isArray(s.m)) { [this.lastCross, this.period, this.accI2, this.pDrive, this.iPrev] = s.m; this.warned = !!s.m[5]; }
  }
  extra() { return this.ok ? { f_osc: this.period > 0 ? 1 / this.period : 0, p_drive: this.pDrive } : null; }
}

/* ------------------------------------------------------------ solar cell (sensors.rs Solar) */
/** solar (+, -): the single-diode model of sensors.rs. The photocurrent isc g / 1000 into an internal junction node, the
 *  junction (common.rs Led: i0 (exp(v / (n cells Vt)) - 1) with the linear continuation of exp_lim above 80, the reverse
 *  side flat below -5 n Vt, 1 pS and gmin across) and the shunt rsh from it to -, the series rs to +. i0 = isc / (exp(voc /
 *  (n Vt)) - 1); with temp / tnom / tc_isc / tc_voc set, isc and voc move by their coefficients and n with the absolute
 *  temperature. */
class Solar extends Dev {
  spec: ParamSpec = { isc: { def: 0.1 }, voc: { def: 0.6 }, n: { def: 1.3 }, cells: { def: 1 }, rs: { def: 0.1 }, rsh: { def: 1e3, gt: 0 }, g: { def: 1000 },
    temp: { def: undefined }, tnom: { def: undefined }, tc_isc: { def: undefined }, tc_voc: { def: undefined } };
  nl = true; iter = true; nInternal = 1;
  is = 1e-9; vte = 0.03; vcrit = 0.6; vd = 0; jd = 0; gd = 0; iph = 0.1;
  setup() {
    const p = this.p, sp = this.part.p ?? {};
    let isc = p.isc, voc = p.voc, n = p.n;
    if (['temp', 'tnom', 'tc_isc', 'tc_voc'].some(k => sp[k] !== undefined && sp[k] !== null && sp[k] !== '')) {
      const t = p.temp ?? 25, tn = p.tnom ?? 25, dT = t - tn;
      isc *= 1 + 0.01 * (p.tc_isc ?? 0) * dT; voc *= 1 + 0.01 * (p.tc_voc ?? 0) * dT; n *= (t + 273.15) / (tn + 273.15);
    }
    this.is = isc / (Math.exp(voc / (n * VT)) - 1);
    this.vte = n * p.cells * VT;
    this.vcrit = this.vte * Math.log(this.vte / (Math.SQRT2 * this.is));
    this.iph = isc * p.g / 1000;
  }
  get j() { return this.internal[0]; }
  /** common.rs Led::iv plus gmin */
  iv(v: number): [number, number] {
    if (v < -5 * this.vte) return [-this.is + 1e-12 * v + 1e-12 * v, 2e-12];
    const x = v / this.vte, e = x > 80 ? Math.exp(80) * (1 + x - 80) : Math.exp(x), de = x > 80 ? Math.exp(80) : e;
    return [this.is * (e - 1) + 1e-12 * v + 1e-12 * v, this.is * de / this.vte + 2e-12];
  }
  stampA(c: Ctx) {
    stG(c, this.n[0], this.j, 1 / Math.max(this.p.rs, 1e-6));
    stG(c, this.j, this.n[1], 1 / this.p.rsh);
  }
  stampZ(c: Ctx) { stI(c, this.n[1], this.j, this.iph); }
  stampNL(c: Ctx) {
    const [id, gd] = this.iv(this.vd);
    this.jd = id; this.gd = gd;
    stG(c, this.j, this.n[1], gd); stI(c, this.j, this.n[1], id - gd * this.vd);
  }
  update(c: Ctx) {
    const vnew = nv(c, this.j) - nv(c, this.n[1]), vold = this.vd;
    const lim = pnjlim(vnew, vold, this.vte, this.vcrit);
    this.vd = lim;
    if (lim !== vnew) return Math.max(Math.abs(lim - vold), 1e-6);
    const dv = vnew - vold;
    if (Math.abs(dv) > 1e-3 * Math.max(Math.abs(vnew), Math.abs(vold)) + 1e-6) return Math.abs(dv);
    // common.rs Led::converged
    const ihat = this.jd + this.gd * dv;
    return Math.abs(ihat - this.jd) > 1e-3 * Math.max(Math.abs(ihat), Math.abs(this.jd)) + 1e-12 ? Math.abs(dv) + 1e-9 : 0;
  }
  pw = 0;
  accept(c: Ctx) { const i = (nv(c, this.n[0]) - nv(c, this.j)) / Math.max(this.p.rs, 1e-6); this.pinI = [i, -i]; this.pw = -(nv(c, this.n[0]) - nv(c, this.n[1])) * i; }
  save() { return this.vd; }
  restore(s: any) { if (typeof s === 'number') this.vd = s; }
  extra() { return { g: this.p.g, p: this.pw }; }
}

/* ------------------------------------------------------------ thermal resistors (thermal.rs ThermR: pptc, ntc, ptc, rtd) */
/** R(T) with its own heat: the rise over ambient is an internal unknown T with Cth dT/dt + T / Rth = P (the charge Cth T
 *  an integration state), P = v^2 / R(T) (a PPTC's hot zone scales it by (1 + x^8)^(0.85 / 8), x = |i| / i_ttrip), the
 *  temperature moved at most 20 K per Newton iteration. Laws as thermal.rs Law::r: NTC beta (or Steinhart-Hart), switching
 *  PTC, linear PTC (KTY), Callendar-Van Dusen RTD, polyfuse log R = log r_ref + s (T - 25) + 5 ln 10 sigmoid((T - t_sw) / 3).
 *  A PPTC's first trip (R above 100 r_ref) makes its cold resistance the post-trip one for the rest of the run. */
const TH_K0 = 273.15;
class ThermR extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; nInternal = 1;
  law: any = null; rth = 1; cth = 1; tamb = 25; pmax = Infinity; vmax = Infinity; pptc: number | null = null; rPost = 0; trippedOnce = false; hot: number | null = null;
  tLast = 25; warned = false; cs = new JCapState(); tl0 = 25; built = false;
  init(): string[] {
    const sp = this.part.p ?? {}, errs: string[] = [], v = this.part.variant, k = this.part.type;
    const num = (key: string, d: number) => { const x = sp[key]; if (x === undefined || x === null || x === '') return d; const f = Number(x); if (!isFinite(f)) { errs.push(`${this.id}: ${key} = ${JSON.stringify(x)} is not a number.`); return d; } return f; };
    const has = (key: string) => sp[key] !== undefined && sp[key] !== null && sp[key] !== '';
    this.tamb = num('t_amb', 25);
    let delta: number, tau: number;
    this.pptc = null; this.hot = null; this.pmax = Infinity; this.vmax = Infinity;
    if (k === 'ntc') {
      const icl = v === 'icl';
      this.law = { k: 'ntc', r25: num('r25', icl ? 5 : 10000), beta: num('beta', icl ? 2800 : 3950), tref: num('t_ref', 25), sh: [num('sh_a', 0), num('sh_b', 0), num('sh_c', 0)] };
      delta = num('dissipation', icl ? 0.012 : 2e-3); tau = num('tau', icl ? 60 : 10); this.pmax = num('pmax', icl ? 2.5 : 0.2);
    } else if (k === 'ptc') {
      if (v === 'linear') this.law = { k: 'ptclin', r25: num('r25', 1000), a: num('alpha', 7.88e-3), b: num('beta2', 1.937e-5) };
      else { const r25 = num('r25', 100); this.law = { k: 'ptcsw', r25, tc: num('t_c', 80), slope: num('slope', 0.15), rmax: num('r_max_ratio', 1e4) * r25 }; }
      delta = num('dissipation', 5e-3); tau = num('tau', 20);
    } else if (k === 'rtd') {
      const ni = v === 'ni1000';
      this.law = { k: 'rtd', r0: num('r0', v === 'pt1000' || ni ? 1000 : 100), a: num('cvd_a', ni ? 5.485e-3 : 3.9083e-3), b: num('cvd_b', ni ? 6.65e-6 : -5.775e-7), c: num('cvd_c', ni ? 0 : -4.183e-12) };
      delta = num('dissipation', 2e-3); tau = num('tau', 3);
    } else {
      const ihold = num('ihold', 0.5), itrip = num('itrip', 1), rmin = num('r_min', 0.15), r1 = num('r1max', 0.6);
      const rmax = num('rmax', Math.min(1.8 * rmin, r1)), rref = 0.5 * (rmin + rmax), tsw = num('t_sw', 125), tTrip = num('t_trip', 0.1);
      const iht = num('i_ttrip', 8 * itrip), ih = 0.5 * (ihold + itrip), span = tsw - 6 - 25;
      const rise = has('pd') ? Math.max(1, num('pd', 0) * span / ((tsw - 25) * ih * ih * rref)) : Math.max(1, num('r_rise', 2.2));
      const sl = Math.log(rise) / span, rth = span / (ih * ih * rref * rise);
      this.law = { k: 'pptc', rref, tsw, s: sl };
      const n = 400, tHi = tsw - 3;
      let integral = 0;
      for (let j = 0; j < n; j++) {
        const t = 25 + (j + 0.5) * (tHi - 25) / n, net = iht * iht * this.r(t)[0] * hotZone(1)[0] - (t - 25) / rth;
        if (net <= 0) { integral = NaN; break; }
        integral += (tHi - 25) / n / net;
      }
      const cth = Number.isFinite(integral) && integral > 0 ? tTrip / integral : iht * iht * rref * tTrip / (tsw - 25);
      delta = 1 / rth; tau = cth * rth; this.vmax = num('vmax', 15); this.pptc = rref;
      this.rPost = 0.5 * (rmax + r1); this.hot = iht;
    }
    this.rth = 1 / delta; this.cth = tau / this.rth;
    // the first build starts cold; a later edit keeps the linearisation and a PPTC's trip (thermal.rs update keeps the state)
    if (!this.built) { this.tLast = this.tamb; this.trippedOnce = false; this.built = true; }
    else if (this.trippedOnce && this.law.k === 'pptc') { this.law = { ...this.law, rref: this.rPost }; this.pptc = this.rPost; }
    return errs;
  }
  /** thermal.rs Law::r: (R, dR/dT) at T (degC) */
  r(t: number): [number, number] {
    const L = this.law;
    switch (L.k) {
      case 'ntc': {
        const tk = Math.max(t + TH_K0, 1), sh = L.sh;
        if (sh[1] !== 0) {
          let y = Math.log(L.r25 * Math.exp(L.beta * (1 / tk - 1 / (L.tref + TH_K0))));
          for (let k = 0; k < 30; k++) { const f = sh[2] * y * y * y + sh[1] * y + sh[0] - 1 / tk, d = 3 * sh[2] * y * y + sh[1], dy = f / d; y -= dy; if (Math.abs(dy) < 1e-12) break; }
          const r = Math.exp(y);
          return [r, r * (-(1 / (tk * tk)) / (3 * sh[2] * y * y + sh[1]))];
        }
        const r = L.r25 * Math.exp(L.beta * (1 / tk - 1 / (L.tref + TH_K0)));
        return [r, -r * L.beta / (tk * tk)];
      }
      case 'ptcsw': {
        const rmin = L.r25 * Math.exp(-0.01 * (L.tc - 25)), lo = L.r25 * Math.exp(-0.01 * (t - 25)), hi = 2 * rmin * Math.exp(L.slope * (t - L.tc));
        const l1 = Math.log(lo), l2 = Math.log(hi), w = 0.2, s = sigmoid((l2 - l1) / w);
        const lm = Math.max(l1, l2) + w * softplus(-Math.abs(l2 - l1) / w), dlm = (1 - s) * -0.01 + s * L.slope;
        const lc = Math.log(L.rmax), s2 = sigmoid((lm - lc) / w), l = Math.min(lm, lc) - w * softplus(-Math.abs(lm - lc) / w);
        const r = Math.exp(l);
        return [r, r * (1 - s2) * dlm];
      }
      case 'ptclin': { const d = t - 25; return [L.r25 * (1 + L.a * d + L.b * d * d), L.r25 * (L.a + 2 * L.b * d)]; }
      case 'rtd': {
        const cc = t < 0 ? L.c : 0;
        const r = L.r0 * (1 + L.a * t + L.b * t * t + cc * (t - 100) * t * t * t), dr = L.r0 * (L.a + 2 * L.b * t + cc * (4 * t * t * t - 300 * t * t));
        return [Math.max(r, 1e-6), dr];
      }
      default: {
        const s = sigmoid((t - L.tsw) / 3), k = 5 * Math.LN10, r = L.rref * Math.exp(k * s + L.s * (t - 25));
        return [r, r * (k * s * (1 - s) / 3 + L.s)];
      }
    }
  }
  get tn() { return this.internal[0]; }
  static tclamp(t: number) { return Math.min(2000, Math.max(-270, t)); }
  stampA(c: Ctx) { stG(c, this.tn, 0, 1 / this.rth + this.cs.k(c) * this.cth); }
  stampZ(c: Ctx) { stI(c, this.tn, 0, this.cs.hist(c, this.cth * this.cs.v)); }
  stampNL(c: Ctx) {
    const [a, b] = this.n, T = this.tn;
    let t = this.tamb + nv(c, T);
    const dt = t - this.tLast;
    this.lim = false;
    if (Math.abs(dt) > 20) { t = this.tLast + 20 * Math.sign(dt); this.lim = true; }
    t = ThermR.tclamp(t);
    this.tLast = t;
    const [r, dr] = this.r(t), g = 1 / r, dg = -dr / (r * r), v = nv(c, a) - nv(c, b);
    stG(c, a, b, g);
    const jt = v * dg;
    const A = c.A, S = c.S;
    if (a > 0 && T > 0) { const i = (a - 1) * S + T - 1; A[i] += jt; gw(A, i); }
    if (b > 0 && T > 0) { const i = (b - 1) * S + T - 1; A[i] -= jt; gw(A, i); }
    const rise = t - this.tamb;
    stI(c, a, b, -jt * rise);
    let p = v * v * g, dpv = 2 * v * g, dpt = v * v * dg;
    if (this.hot !== null) {
      const x = Math.abs(v * g) / this.hot, [f, df] = hotZone(x), dxv = Math.sign(v) * g / this.hot, dxt = Math.abs(v) * dg / this.hot;
      const p0 = p, dpv0 = dpv, dpt0 = dpt;
      p = p0 * f; dpv = dpv0 * f + p0 * df * dxv; dpt = dpt0 * f + p0 * df * dxt;
    }
    if (a > 0) { const i = (T - 1) * S + a - 1; A[i] -= dpv; gw(A, i); }
    if (b > 0) { const i = (T - 1) * S + b - 1; A[i] += dpv; gw(A, i); }
    { const i = (T - 1) * S + T - 1; A[i] -= dpt; gw(A, i); }
    c.z[T - 1] += p - dpv * v - dpt * rise;
  }
  lim = false;
  update(c: Ctx) { const d = Math.abs(this.tamb + nv(c, this.tn) - this.tLast); return this.lim ? Math.max(d, 1e-3) : d < 1e-3 ? 0 : d; }
  accept(c: Ctx) {
    const t = this.tamb + nv(c, this.tn), v = nv(c, this.n[0]) - nv(c, this.n[1]), [r] = this.r(ThermR.tclamp(t)), p = v * v / r;
    this.cs.accept(c, this.cth * nv(c, this.tn), this.cth * this.cs.v, nv(c, this.tn));
    this.pinI = [v / r, -v / r];
    if (!this.warned && p > this.pmax) { this.warned = true; this.events.push(`${this.id} power ${p.toPrecision(3)} W is above its rating pmax = ${this.pmax} W.`); }
    if (!this.warned && Math.abs(v) > this.vmax) { this.warned = true; this.events.push(`${this.id} voltage ${Math.abs(v).toPrecision(3)} V is above its rating vmax = ${this.vmax} V.`); }
    // a PPTC's first trip: from now on its cold resistance is the post-trip one
    if (this.pptc !== null && this.law.k === 'pptc' && !this.trippedOnce && r > 100 * this.pptc) {
      this.trippedOnce = true; this.law = { ...this.law, rref: this.rPost }; this.pptc = this.rPost; this.changed = true;
    }
    this.tl0 = t;
  }
  lte(c: Ctx, o: LteRec) { this.cs.rec(c, o, this.cth * nv(c, this.tn), this.cth * this.cs.v); }
  save() { return [this.cs.v, this.cs.i, this.tLast, this.trippedOnce ? 1 : 0, this.warned ? 1 : 0, this.tl0]; }
  restore(s: any) {
    if (!Array.isArray(s) || s.length < 6) return;
    [this.cs.v, this.cs.i, this.tLast] = s; this.warned = !!s[4]; this.tl0 = s[5];
    if (s[3] && !this.trippedOnce && this.law?.k === 'pptc') { this.trippedOnce = true; this.law = { ...this.law, rref: this.rPost }; this.pptc = this.rPost; }
  }
  // a turned-down step keeps the linearisation temperature as the solve left it (thermal.rs t_last is not step state)
  snap() { return [this.save(), this.tLast]; }
  unsnap(s: any) { const tl = this.tLast; this.restore(s[0]); this.tLast = tl; }
  extra(): Record<string, number> {
    const t = this.tl0, r = this.r(ThermR.tclamp(t))[0];
    return this.pptc !== null ? { T: t, r, tripped: r > 100 * this.pptc ? 1 : 0 } : { T: t, r };
  }
}
/** thermal.rs hot_zone: (1 + x^8)^(q / 8) and its derivative, q = 0.85 */
function hotZone(x: number): [number, number] {
  const q = 0.85, x8 = x ** 8;
  return [(1 + x8) ** (q / 8), q * x ** 7 * (1 + x8) ** (q / 8 - 1)];
}

/* ------------------------------------------------------------ hall current sensor and analog sensor (analog.rs Amp) */
/** analog.rs Amp for isense_hall (ip+, ip-, vcc, gnd, out, filt) and asensor (VCC, GND, OUT): a pole node Y (tau farad to
 *  ground, an integration state) driven to the target tc by a forward-difference row (tau dY/dt = tc - Y), tc clamped
 *  0.02 V (hall 0.03 V) inside the supply by sclamp; the output follows Y through r with the current from the rail that
 *  sources it, and the supply draws i0 tanh(v / 0.3). Hall: tc = gnd + vcc / 2 + sens (ip / 5 V) vcc with ip through
 *  r_ip, Y drives FILT through 1.7 kohm and OUT buffers FILT through 10 ohm; pole at bw (80 kHz). Sensor: tc = gnd +
 *  offset + sens x (times vcc / vcc_ref when ratiometric), through rout (100 ohm), tau (1 us at least). */
class AnaAmp extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; nInternal = 1;
  hall = false; tau = 1e-6; r = 100; rail = 0.02; i0 = 60e-6; sens = 0.185; rip = 1.2e-3; x = 25; offset = 0; ratio = false; vref = 5;
  cs = new JCapState();
  lv: number[][] = [[], [], []];
  init(): string[] {
    const sp = this.part.p ?? {}, errs: string[] = [];
    const num = (k: string, d: number) => { const v = sp[k]; if (v === undefined || v === null || v === '') return d; const f = Number(v); if (!isFinite(f)) { errs.push(`${this.id}: ${k} = ${JSON.stringify(v)} is not a number.`); return d; } return f; };
    this.hall = this.part.type === 'isense_hall';
    if (this.hall) {
      this.rip = num('r_ip', 1.2e-3); this.sens = num('sens', 0.185); this.r = 1.7e3; this.rail = 0.03; this.i0 = 10e-3;
      this.tau = 1 / (2 * Math.PI * num('bw', 80e3));
    } else {
      this.x = num('x', 25); this.sens = num('sens', 0.01); this.offset = num('offset', 0); this.ratio = num('ratiometric', 0) >= 0.5; this.vref = num('vcc_ref', 5);
      this.r = num('rout', 100); this.rail = 0.02; this.i0 = num('icc', 60e-6); this.tau = Math.max(num('tau', 0), 1e-6);
    }
    return errs;
  }
  get y() { return this.internal[0]; }
  /** [vp, vn] pins and the nodes of the target row, the output stage and the hall's buffer */
  vp() { return this.hall ? this.n[2] : this.n[0]; }
  vn() { return this.hall ? this.n[3] : this.n[1]; }
  tgtNodes() { return this.hall ? [this.y, this.n[0], this.n[1], this.n[2], this.n[3]] : [this.y, this.n[0], this.n[1]]; }
  outNodes() { return this.hall ? [this.n[5], this.vp(), this.vn(), this.y] : [this.n[2], this.vp(), this.vn(), this.y]; }
  bufNodes() { return [this.n[4], this.vp(), this.vn(), this.n[5]]; }
  /** analog.rs amp_target: the row of Y, Y - tc */
  target(v: number[], i: FdOut) {
    let t: number, lo: number, hi: number;
    if (this.hall) { const ip = (v[1] - v[2]) / this.rip, vcc = v[3] - v[4]; t = v[4] + 0.5 * vcc + this.sens * ip * vcc / 5; lo = v[4]; hi = v[3]; }
    else { const vcc = v[1] - v[2], o = this.offset + this.sens * this.x; t = v[2] + (this.ratio ? o * vcc / this.vref : o); lo = v[2]; hi = v[1]; }
    const rail = Math.min(this.rail, 0.25 * Math.max(Math.abs(hi - lo), 1e-3));
    const tc = sclamp(t, lo + rail, hi - rail, 0.02);
    for (let k = 1; k < i.length; k++) i[k] = 0;
    i[0] = v[0] - tc;
  }
  /** analog.rs out_stage: OUT follows Y through r, the current from the rail that sources it */
  static stage(r: number, v: number[], i: FdOut) {
    const io = (v[0] - v[3]) / r, w = 1e-7;
    i[0] = io; i[1] = smax2(-io, 0, w); i[2] = -smax2(io, 0, w); i[3] = 0;
  }
  stampA(c: Ctx) {
    stG(c, this.y, 0, this.cs.k(c) * this.tau);
    if (this.hall) stG(c, this.n[0], this.n[1], 1 / this.rip);
  }
  stampZ(c: Ctx) { stI(c, this.y, 0, this.cs.hist(c, this.tau * this.cs.v)); }
  stampNL(c: Ctx) {
    const blocks: [number[], (v: number[], o: FdOut) => void][] = [[this.tgtNodes(), (v, o) => this.target(v, o)], [this.outNodes(), (v, o) => AnaAmp.stage(this.r, v, o)]];
    if (this.hall) blocks.push([this.bufNodes(), (v, o) => AnaAmp.stage(10, v, o)]);
    blocks.forEach(([nd, f], k) => { const v = nd.map(q => nv(c, q)); this.lv[k] = v.slice(); fdStamp(c, nd, v, f); });
    // the supply current i0 tanh(v / 0.3), vcc -> gnd
    const vs = nv(c, this.vp()) - nv(c, this.vn()), th = Math.tanh(vs / 0.3), gg = this.i0 * (1 - th * th) / 0.3;
    stG(c, this.vp(), this.vn(), gg); stI(c, this.vp(), this.vn(), this.i0 * th - gg * vs);
    this.lv[3] = [vs];
  }
  update(c: Ctx) {
    let d = fdMoved(c, this.tgtNodes(), this.lv[0]);
    d = Math.max(d, fdMoved(c, this.outNodes(), this.lv[1]));
    if (this.hall) d = Math.max(d, fdMoved(c, this.bufNodes(), this.lv[2]));
    const vs = nv(c, this.vp()) - nv(c, this.vn()), dv = Math.abs(vs - (this.lv[3]?.[0] ?? vs));
    return Math.max(d, dv > 1e-6 + 1e-3 * Math.abs(vs) ? dv : 0);
  }
  accept(c: Ctx) {
    const pin = this.n.map(() => 0), i4 = [0, 0, 0, 0];
    const at = (nd: number[]) => nd.map(q => nv(c, q));
    const oN = this.outNodes(), ov = at(oN);
    AnaAmp.stage(this.r, ov, i4);
    const op = this.hall ? 5 : 2, vpP = this.hall ? 2 : 0, vnP = this.hall ? 3 : 1;
    pin[op] += i4[0]; pin[vpP] += i4[1]; pin[vnP] += i4[2];
    if (this.hall) {
      const il = (nv(c, this.n[0]) - nv(c, this.n[1])) / this.rip; pin[0] += il; pin[1] -= il;
      AnaAmp.stage(10, at(this.bufNodes()), i4); pin[4] += i4[0]; pin[vpP] += i4[1]; pin[vnP] += i4[2];
    }
    const is = this.i0 * Math.tanh((nv(c, this.vp()) - nv(c, this.vn())) / 0.3); pin[vpP] += is; pin[vnP] -= is;
    this.pinI = pin;
    this.cs.accept(c, this.tau * nv(c, this.y), this.tau * this.cs.v, nv(c, this.y));
  }
  lte(c: Ctx, o: LteRec) { this.cs.rec(c, o, this.tau * nv(c, this.y), this.tau * this.cs.v); }
  save() { return [this.cs.v, this.cs.i]; }
  restore(s: any) { if (Array.isArray(s) && s.length >= 2) [this.cs.v, this.cs.i] = s; }
}

const resWants = (sp: Record<string, any>) => !!(Number(sp.tc1) || Number(sp.tc2)) || !!(anyNum(sp, 'vc1') || anyNum(sp, 'vc2')) || posNum(sp, 'esl') > 0 || posNum(sp, 'cp') > 0;
const capWants = (sp: Record<string, any>) => !!(Number(sp.tc1) || Number(sp.tc2)) || posNum(sp, 'rleak') > 0 || posNum(sp, 'esl') > 0 || capLaw(sp) !== null;
const indWants = (sp: Record<string, any>) => !!(Number(sp.tc1) || Number(sp.tc2)) || indLaw(sp) !== null || posNum(sp, 'srf') > 0 || posNum(sp, 'cp') > 0 || (isFinite(Number(sp.rp)) && Number(sp.rp) > 0);
/** a constructor that builds the extended model when the part sets one of the datasheet keys, else the plain one */
function pickModel(Plain: new (part: BscPart, n: number[]) => Dev, Ext: new (part: BscPart, n: number[]) => Dev, wants: (sp: Record<string, any>) => boolean) {
  return function (part: BscPart, n: number[]) { return new ((wants(part.p ?? {}) ? Ext : Plain))(part, n); } as unknown as new (part: BscPart, n: number[]) => Dev;
}
/** keys whose change adds or removes nodes or branches, or switches the model: the engine rebuilds (state kept) */
export const PASSIVE_STRUCT_KEYS = new Set(['tc1', 'tc2', 'vc1', 'vc2', 'esl', 'esr', 'cp', 'rp', 'rleak', 'cbias', 'lisat', 'srf', 'ic', 'dc_bias', 'isat']);
export const PASSIVE_TYPES = new Set(['res', 'cap', 'ind']);

/* ------------------------------------------------------------ registry */
type DevCtor = new (part: BscPart, n: number[]) => Dev;
/** semi.rs mosfet: a MOSFET of variant vdmos (or vdmos = 1) is the VDMOS model, one of level 7, 8 or 49 the BSIM3v3 one: j1/vdmos.ts and j1/bsimfet.ts
 *  register them here */
export const MOS_ALT: { vdmos: DevCtor | null; bsim3: DevCtor | null } = { vdmos: null, bsim3: null };
const isVdmos = (part: BscPart) => { const v = part.p?.vdmos; return part.variant === 'vdmos' || (typeof v === 'boolean' ? v : Number(v) !== 0 && v !== undefined && v !== null && v !== '' && Number.isFinite(Number(v))); };
/** a part with `loss_model` = 1 is the ideal switch with losses (loss.ts registers it here) */
export const LOSS_ALT: { dev: DevCtor | null } = { dev: null };
export const lossDev = (part: BscPart, n: number[]): Dev | null => (LOSS_ALT.dev && lossWants(part) ? new LOSS_ALT.dev(part, n) : null);
const Mosfet = function (part: BscPart, n: number[]) { return lossDev(part, n) ?? (isVdmos(part) && MOS_ALT.vdmos ? new MOS_ALT.vdmos(part, n) : isBsim3(Math.trunc(Number(part.p?.level))) && MOS_ALT.bsim3 ? new MOS_ALT.bsim3(part, n) : new Mos(part, n)); } as unknown as DevCtor;
/** prot.rs owns a diode of variant tvs_bi (a bidirectional TVS, two breakdown junctions back to back): j6/prot.ts registers
 *  its model here, every other diode stays the Diode below */
export const DIODE_ALT: { tvs_bi: DevCtor | null } = { tvs_bi: null };
const DiodeOrTvs = function (part: BscPart, n: number[]) { return lossDev(part, n) ?? (part.variant === 'tvs_bi' && DIODE_ALT.tvs_bi ? new DIODE_ALT.tvs_bi(part, n) : new Diode(part, n)); } as unknown as DevCtor;
export const DEVICES: Record<string, DevCtor> = {
  res: pickModel(Res, ResX, resWants), pot: Pot, cap: pickModel(Cap, CapX, capWants), ind: pickModel(Ind, IndX, indWants), wireseg: Wireseg, xfmr: Xfmr, switch: Switch, fuse: Fuse, vswitch: VSwitch,
  vdc: Vdc, vsin: Vsin, vpulse: Vpulse, vpwl: Vpwl, vfunc: Vfunc, vsquare: Vsquare, battery: Battery, idc: Idc, isin: Isin, ifunc: Ifunc, vcvs: pickModel(Vcvs, PolySrc, polyWants), vccs: pickModel(Vccs, PolySrc, polyWants), ccvs: pickModel(Ccvs, PolySrc, polyWants), cccs: pickModel(Cccs, PolySrc, polyWants),
  diode: DiodeOrTvs, led: Led, npn: Bjt, pnp: Bjt, nmos: Mosfet, pmos: Mosfet,
  opamp: OpAmp, comparator: Comparator, vref: Vref, timer555: Timer555, reg: Reg, pwmgen: PwmGen, ctrl: Ctrl,
  gate: Gate, xfmr_wdg: XfmrWdg, xfmr_multi: XfmrMulti, ind_matrix: IndMatrix, njf: Jfet, pjf: Jfet, tline: TLine, ldo: Ldo, dcmotor: DcMotor, xtal: Bvd, resonator: Bvd, solar: Solar, pptc: ThermR, ntc: ThermR, ptc: ThermR, rtd: ThermR, isense_hall: AnaAmp, asensor: AnaAmp,
  not: Logic, and: Logic, or: Logic, nand: Logic, nor: Logic, xor: Logic, dff: Logic, counter4: Logic, jkff: Logic, tff: Logic, dlatch: Logic, srlatch: Logic,
};

/** Types whose two pins act as an ideal voltage source (for E_VSRC_LOOP / E_VSRC_SHORT). */
export const VSRC_TYPES = new Set(['vdc', 'vsin', 'vpulse', 'vpwl', 'vfunc', 'vsquare', 'vcvs', 'ccvs']);
export const ISRC_TYPES = new Set(['idc', 'isin', 'ifunc', 'vccs', 'cccs']);

/** Pin groups that conduct at DC (for E_FLOATING_NET). -1 in a group means "ground". */
export function dcGroups(part: BscPart): number[][] {
  const n = part.pins.length;
  switch (part.type) {
    case 'gnd': return gndDomain(part.p) ? [[0, -1]] : [];
    case 'cap': case 'idc': case 'isin': case 'ifunc': return [];
    // osc.rs dc_info: capacitive at DC, no internal DC path
    case 'xtal': case 'resonator': return [];
    case 'vccs': case 'vcvs': return [[0, 1]];
    case 'ccvs': case 'cccs': return Array.from({ length: Math.max(1, Math.floor(n / 2)) }, (_, k) => [2 * k, 2 * k + 1]);
    case 'xfmr': return [[0, 1], [2, 3]];
    case 'xfmr_wdg': {
      // xfmr_wdg.rs dc_groups: the pins of each winding are joined
      const w = part.p?.windings;
      if (!Array.isArray(w)) return [[0, 1], [2, 3]];
      const g: number[][] = []; let f = 0;
      for (const o of w) { const k = Array.isArray(o?.pins) ? o.pins.length : 0; g.push(Array.from({ length: k }, (_, j) => f + j)); f += k; }
      return f === n ? g : [Array.from({ length: n }, (_, i) => i)];
    }
    case 'vswitch': return [[0, 1]];
    // checks.rs dc_info: each winding carries a nano-ohm at DC, so its two pins are one group; the matrix joins no two
    // windings
    case 'ind_matrix': return Array.from({ length: Math.floor(n / 2) }, (_, k) => [2 * k, 2 * k + 1]);
    // tline.rs dc_info: A+ to B+, and A- to B- through rref (default 1 mOhm)
    case 'tline': return Number(part.p?.rref ?? 1e-3) > 0 ? [[0, 2], [1, 3]] : [[0, 2]];
    // power.rs dc_info: every pin but PG joined
    case 'ldo': { const pg = (LDO_PINS[part.variant ?? 'fixed3'] ?? []).indexOf('PG'); return [Array.from({ length: n }, (_, i) => i).filter(i => i !== pg)]; }
    case 'nmos': case 'pmos': return n > 3 ? [[0, 2, 3]] : [[0, 2]];
    case 'njf': case 'pjf': return [[0, 1, 2]];
    case 'igbt': return [[0, 2]];
    case 'opamp': return n >= 5 ? [[2, -1], [3, -1], [4, -1]] : [[2, -1]];
    case 'comparator': return [[2, -1], [3, -1], [4, -1]];
    case 'timer555': return [[0, 2, 4, 6, 7, -1]];
    case 'not': case 'and': case 'or': case 'nand': case 'nor': case 'xor': return [[n - 1, -1]];
    case 'dff': case 'dlatch': case 'srlatch': return [[2, -1], [3, -1]];
    case 'jkff': return [[5, -1], [6, -1]];
    case 'tff': return [[4, -1], [5, -1]];
    case 'counter4': return [[1, 2, 3, 4, -1]];
    case 'pwmgen': return [[1, 2]];
    case 'ctrl': return [Array.from({ length: n }, (_, i) => i)];
    case 'vref': return part.variant === 'shunt' ? [[0, 1]] : [[0, 1]];
    default: return [Array.from({ length: n }, (_, i) => i)];
  }
}
