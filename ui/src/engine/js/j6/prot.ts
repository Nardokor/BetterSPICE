// scr, triac, diac (diac / sidac / tss), gdt (2pin / 3pin), mov, crd and the diode variant tvs_bi: the thyristors and surge
// parts of crates/bs-engine/src/devices/ext/prot.rs, line for line.
// - Thyristor: the latching ssr.rs Triac core between the main terminals, fired by its trigger and held until |i| < ih:
//   scr: the gate junction g -> k (vgt at igt) fires it while ig >= igt with v > 0, above vdrm, or above dvdt_crit; it
//   conducts one way. triac: gate junctions g <-> mt1 both ways, fired by |ig| >= igt in the quadrants listed
//   (123 by default), or above vdrm. diac: fired above vbo, on-state von behind ron. gdt: fired above the spark-over
//   v_spark (1 + k_imp log10(max(dv/dt / 100, 1))), dv/dt the secant over the last 100 ns of accepted history, glow at
//   v_glow below i_glow and arc at v_arc above it (back below i_glow / 2), 1 pF across, 50 steps per turn-on or turn-off
//   edge; 3pin: an a - gnd and a b - gnd gap.
// - Mov: i = 1 mA sign(v) (|v| / v1ma)^alpha behind r_bulk on an internal node, c across, the step in the conducting region
//   limited to two exponential scales, the absorbed energy (trapezoidal) with W_RATING once over e_max.
// - Crd: the current regulating diode ip tanh(1.3 v / vk) (1 + v / 1000 V), 1 nS below 0 V, the reverse diode, Newton steps
//   limited to 1.5 vk while forward.
// - tvs_bi: breakdown at +-bv behind rdyn (prot.rs Clamp), cj0 across.
import type { BscPart } from '../../types';
import { Dev, nv, stG, stI, DIODE_ALT, type Ctx, type LteRec, type ParamSpec } from '../devices';
import type { DevCtor } from './index';
import { num, str, Cap2, type CLed } from '../j1/common';
import { Clamp, rating, type Wd } from '../j4/bcommon';
import { Triac, led, variantErr, solCtx } from './common-b';

const DIAC_VARIANTS = ['diac', 'sidac', 'tss'];
const GDT_VARIANTS = ['2pin', '3pin'];
/** gdt: the window of accepted history the impulse spark-over takes dv/dt over */
const GDT_DVDT_WIN = 100e-9;
/** gdt: steps per turn-on / turn-off edge */
const GDT_EDGE_STEPS = 50;
const pinCount = (kind: string, v: string | undefined) => (kind === 'scr' || kind === 'triac' ? 3 : kind === 'gdt' && v === '3pin' ? 3 : 2);

type Kind = 'scr' | 'triac' | 'diac' | 'gdt';
/** prot.rs Thyristor (without the Device wrapper): one main switch, its gate junctions, a 3pin gdt's second gap */
class Thy {
  kind: Kind; main: Triac; gates: [CLed, number][] = []; a: number; b: number;
  igt = 0; vdrm: number; dvdt: number; quads: boolean[]; vPrev = 0; tPrev = 0; vSpark: number; kImp: number;
  cap: Cap2 | null; third: Thy | null = null; firedN = 0;
  vGlow: number; vArc: number; iGlow: number; arc = false;
  /** gdt: the accepted (t, v) points covering the last window, oldest first */
  hist: [number, number][] = [];
  constructor(p: BscPart, n: number[], ia: number, ib: number) {
    const kind = p.type as Kind;
    this.kind = kind;
    if (kind === 'scr') {
      const vtm = num(p, 'vtm', 1.4), itm = num(p, 'itm', 5);
      this.main = new Triac(n[0], n[1], 0.3 * vtm / itm, 1e9, 0.7 * vtm, num(p, 'ih', 5e-3), null);
      this.main.unidirectional = true;
      this.gates = [[led(n[2], n[1], num(p, 'vgt', 0.8), num(p, 'igt', 200e-6), 1.5), 1]];
      this.igt = num(p, 'igt', 200e-6);
    } else if (kind === 'triac') {
      const vtm = num(p, 'vtm', 1.5), itm = num(p, 'itm', 10);
      // main terminals: mt2 (pin 1) -> mt1 (pin 0)
      this.main = new Triac(n[1], n[0], 0.3 * vtm / itm, 1e9, 0.7 * vtm, num(p, 'ih', 15e-3), null);
      this.main.ihNeg = num(p, 'ih_neg', this.main.ih);
      const vgt = num(p, 'vgt', 1), igt = num(p, 'igt', 10e-3);
      this.gates = [[led(n[2], n[0], vgt, igt, 1.5), 1], [led(n[0], n[2], vgt, igt, 1.5), -1]];
      this.igt = igt;
    } else if (kind === 'diac') {
      const v = p.variant ?? 'diac';
      const vbo = num(p, 'vbo', v === 'sidac' ? 120 : v === 'tss' ? 58 : 32);
      const von = v === 'diac' ? vbo - num(p, 'dv', 6) : 2;
      const ron = num(p, 'ron', v === 'diac' ? 5 : 0.5), ih = num(p, 'ih', v === 'diac' ? 1e-4 : 0.05);
      this.main = new Triac(n[0], n[1], ron, 1e9, von, ih, null);
      this.igt = vbo;
    } else {
      this.main = new Triac(n[ia], n[ib], 0.5, 1e10, num(p, 'v_arc', 15), num(p, 'i_hold', 0.1), null);
    }
    this.a = n[ia]; this.b = n[ib];
    this.vdrm = num(p, 'vdrm', 600); this.dvdt = num(p, 'dvdt_crit', 50e6);
    this.quads = ['1', '2', '3', '4'].map((q) => (str(p, 'quadrants') ?? '123').includes(q));
    this.vSpark = num(p, 'v_spark', 90); this.kImp = num(p, 'k_imp', 0.1);
    this.cap = kind === 'gdt' ? new Cap2(n[ia], n[ib]) : null;
    this.vGlow = num(p, 'v_glow', 0.7 * num(p, 'v_spark', 90)); this.vArc = num(p, 'v_arc', 15); this.iGlow = num(p, 'i_glow', 0.5);
    // a fired gap starts in glow
    if (kind === 'gdt') this.main.vtm = this.vGlow;
  }
  /** gdt mode wanted at the solution: arc above i_glow, back to glow below i_glow / 2 */
  glowArc(c: Ctx, t: number) {
    if (this.kind !== 'gdt' || !this.main.on()) return false;
    const i = Math.abs(this.main.currentAt(c, t));
    return this.arc ? i > 0.5 * this.iGlow : i > this.iGlow;
  }
  gateI(c: Ctx) { let s = 0; for (const [g, k] of this.gates) s += k * g.current(c); return s; }
  /** the main-terminal voltage (a - b; triac: mt2 - mt1) */
  vmain(c: Ctx) { return this.kind === 'triac' ? nv(c, this.b) - nv(c, this.a) : nv(c, this.a) - nv(c, this.b); }
  trigger(c: Ctx, t: number): boolean {
    const v = this.vmain(c);
    switch (this.kind) {
      case 'scr': {
        const ig = this.gateI(c), dvdt = t > this.tPrev ? (v - this.vPrev) / (t - this.tPrev) : 0;
        return (ig >= this.igt && v > 0) || v > this.vdrm || dvdt > this.dvdt;
      }
      case 'triac': {
        const ig = this.gateI(c), quad = v < 0 ? (ig < 0 ? 2 : 3) : ig < 0 ? 1 : 0;
        return (Math.abs(ig) >= this.igt && this.quads[quad]) || Math.abs(v) > this.vdrm;
      }
      case 'diac': return Math.abs(v) > this.igt;
      default: {
        const dvdt = Math.abs(this.dvdtWindow(v, t));
        const vs = this.vSpark * (1 + this.kImp * Math.log10(Math.max(dvdt / 100, 1)));
        return Math.abs(v) > vs;
      }
    }
  }
  /** gdt: dv/dt of the gap voltage v at t as (v(t) - v(t - W)) / W, v(t - W) interpolated in the accepted points */
  dvdtWindow(v: number, t: number): number {
    const tw = t - GDT_DVDT_WIN;
    let tb = t, vb = v;
    for (let k = this.hist.length - 1; k >= 0; k--) {
      const [ta, va] = this.hist[k];
      if (ta >= tb) return 0;
      if (ta <= tw) { const vw = va + (vb - va) * (tw - ta) / (tb - ta); return (v - vw) / GDT_DVDT_WIN; }
      tb = ta; vb = va;
    }
    return t > tb ? (v - vb) / (t - tb) : 0;
  }
  pushHist(t: number, v: number, dc: boolean) {
    const h = this.hist;
    if (dc || (h.length && t < h[h.length - 1][0])) h.length = 0;
    if (h.length && t === h[h.length - 1][0]) h.pop();
    h.push([t, v]);
    while (h.length > 2 && h[1][0] <= t - GDT_DVDT_WIN) h.shift();
  }
  edgeStepLimit(t: number): number {
    const e = this.main.edge;
    const own = e.moving(t) && t >= e.t0 ? e.tr / GDT_EDGE_STEPS : Infinity;
    return this.third ? Math.min(own, this.third.edgeStepLimit(t)) : own;
  }
  stampA(c: Ctx) { this.cap?.stampA(c, 1e-12); this.third?.stampA(c); }
  stampZ(c: Ctx) { this.cap?.stampZ(c, 1e-12); this.third?.stampZ(c); }
  stampNL(c: Ctx) { this.main.stamp(c); for (const [g] of this.gates) g.stamp(c); this.third?.stampNL(c); }
  limit(c: Ctx) { let l = false; for (const [g] of this.gates) if (g.limit(c)) l = true; return l; }
  converged(c: Ctx) { return this.gates.every(([g]) => g.converged(c)); }
  event(c: Ctx): boolean {
    if (c.dc) return false;
    const cmd = this.trigger(c, c.t);
    return this.main.event(c, c.t, cmd) || (this.third !== null && this.third.event(c)) || this.glowArc(c, c.t) !== this.arc;
  }
  /** at the solution `c` (`cl` is the same point: engine.rs load_states_at_solution) */
  accept(c: Ctx, cl: Ctx): boolean {
    const dc = !!c.dc, cmd = this.trigger(c, c.t), was = this.main.on();
    let ch = this.main.accept(c, c.t, cmd, dc);
    if (!was && this.main.on()) this.firedN++;
    if (this.kind === 'gdt') {
      const arc = this.main.on() && this.glowArc(c, c.t);
      if (arc !== this.arc) { this.arc = arc; this.main.vtm = arc ? this.vArc : this.vGlow; ch = true; }
    }
    this.vPrev = this.vmain(c);
    // A uic start's all-zero point is not a previous accepted point: the first transient secant would read 12 V over the
    // first (short) step as a dv/dt and fire the SCR that the circuit never drove through a slew (prot.rs
    // Thyristor::accept sets t_prev = -infinity for an scr at a uic point). The GDT's 100 ns history keeps the point.
    this.tPrev = this.kind === 'scr' && c.uic ? -Infinity : c.t;
    if (this.kind === 'gdt') this.pushHist(c.t, this.vPrev, dc);
    this.cap?.accept(cl, 1e-12);
    if (this.third && this.third.accept(c, cl)) ch = true;
    return ch;
  }
  lte(c: Ctx, o: LteRec) { this.cap?.rec(c, o, 1e-12); this.third?.lte(c, o); }
  nextBreakpoint(t: number): number { const b = this.main.nextBreakpoint(t); return this.third ? Math.min(b, this.third.nextBreakpoint(t)) : b; }
  save(): number[] {
    const v = [this.arc ? 1 : 0, this.firedN, this.vPrev, this.tPrev, this.main.vtm];
    this.main.saveInto(v);
    if (this.third) v.push(...this.third.save());
    return v;
  }
  restore(s: number[]) {
    if (s.length < 8) return;
    this.arc = s[0] !== 0; this.firedN = s[1]; this.vPrev = s[2]; this.tPrev = s[3]; this.main.vtm = s[4];
    this.hist = [];
    if (this.kind === 'gdt') this.hist.push([this.tPrev, this.vPrev]);
    this.main.restoreFrom(s, 5);
    if (this.third) this.third.restore(s.slice(8));
  }
}

class Thyristor extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  ok = true; th!: Thy; built = false;
  diags: Wd[] = [];
  /** a gas tube's capacitor charge, its discrete decisions and its pin currents are the solution's (engine.rs
   *  load_states_at_solution; xs is the stamp context's x) */
  xs: Float64Array | null = null;
  setup() {
    const p = this.part, v = p.variant;
    const prev = this.built && this.ok ? this.save() : null;
    this.loadDiags = [];
    const allowed = p.type === 'diac' ? DIAC_VARIANTS : p.type === 'gdt' ? GDT_VARIANTS : null;
    if (allowed && !allowed.includes(v ?? allowed[0])) { this.loadDiags = [variantErr(this.id, p.type, v, allowed)]; this.ok = false; this.open = true; return; }
    if (p.type === 'triac') {
      const q = str(p, 'quadrants');
      if (q !== undefined && (q === '' || ![...q].every(ch => ch >= '1' && ch <= '4'))) {
        this.loadDiags = [{ code: 'E_PARAM', message: `${this.id} (triac) parameter quadrants = ${q} must list the trigger quadrants, like 123 or 1234.`, fix: `Set ${this.id} quadrants to digits 1 to 4.` }];
        this.ok = false; this.open = true; return;
      }
    }
    if (this.n.length !== pinCount(p.type, v)) {
      this.loadDiags = [{ code: 'E_MODEL', message: `The JS live engine has no model for ${p.type} variant ${v} with ${this.n.length} pins (${this.id}), so it is left open.`, fix: 'Use the WASM engine or Simulate for this part type.', severity: 'warning' }];
      this.ok = false; this.open = true; return;
    }
    this.ok = true;
    if (p.type === 'gdt' && this.n.length === 3) { this.th = new Thy(p, this.n, 0, 2); this.th.third = new Thy(p, this.n, 1, 2); }
    else this.th = new Thy(p, this.n, 0, 1);
    this.pinI = this.n.map(() => 0);
    if (prev) this.restore(prev);
    this.built = true;
  }
  stampA(c: Ctx) { if (this.ok) this.th.stampA(c); }
  stampZ(c: Ctx) { if (this.ok) this.th.stampZ(c); }
  stampNL(c: Ctx) { if (this.ok) { this.xs = c.x; this.th.stampNL(c); } }
  limitLoad(c: Ctx, _pred: boolean) { return this.ok ? this.th.limit(c) : false; }
  converged(c: Ctx) { return !this.ok || this.th.converged(c); }
  event(c: Ctx) { return this.ok && this.th.event(c); }
  accept(cl: Ctx) {
    if (!this.ok) return;
    const c = solCtx(cl, this.xs);
    if (this.th.accept(c, cl)) this.changed = true;
    this.pins(c);
  }
  lte(c: Ctx, o: LteRec) { if (this.ok) this.th.lte(c, o); }
  nextBreakpoint(t: number) { return this.ok ? this.th.nextBreakpoint(t) : Infinity; }
  /** gdt: 50 steps per moving edge (prot.rs step_limit from the last accepted point) */
  maxStep() { return this.ok && this.part.type === 'gdt' ? this.th.edgeStepLimit(this.th.main.tAcc) : Infinity; }
  pins(c: Ctx) {
    const th = this.th, out = this.n.map(() => 0), i = th.main.current(c);
    switch (th.kind) {
      case 'triac': {
        out[1] += i; out[0] -= i;
        const ig1 = th.gates[0][0].current(c), ig2 = th.gates[1][0].current(c);
        out[2] += ig1 - ig2; out[0] += ig2 - ig1;
        break;
      }
      case 'scr': { out[0] += i; out[1] -= i; const ig = th.gates[0][0].current(c); out[2] += ig; out[1] -= ig; break; }
      case 'diac': out[0] += i; out[1] -= i; break;
      default: {
        const ic = th.cap ? th.cap.current() : 0;
        if (th.third) {
          const t3 = th.third, i2 = t3.main.current(c) + (t3.cap ? t3.cap.current() : 0);
          out[0] += i + ic; out[2] -= i + ic + i2; out[1] += i2;
        } else { out[0] += i + ic; out[1] -= i + ic; }
      }
    }
    this.pinI = out;
  }
  /** a turned-down step goes back to the gate junctions' load points before it */
  snap() { return this.ok ? this.th.gates.map(([g]) => g.vd) : null; }
  unsnap(s: any) { if (this.ok && s) this.th.gates.forEach(([g], k) => { g.vd = s[k]; }); }
  /** a latched SCR / triac / gas tube keeps conducting across a topology edit */
  save() { return this.ok ? this.th.save() : null; }
  restore(s: any) { if (this.ok && Array.isArray(s)) this.th.restore(s); }
  takeDiags() { const d = this.diags; this.diags = []; return d; }
  extra() { return this.ok ? { state: this.th.kind === 'gdt' && this.th.arc ? 2 : this.th.main.on() ? 1 : 0 } : null; }
}

/** prot.rs Mov: a metal-oxide varistor */
class Mov extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  nInternal = 1;
  cv = 100e-12; v1 = 470; alpha = 30; rb = 1; eMax = 10; vlast = 0; energy = 0; pAcc = 0; warned = false;
  cap!: Cap2; diags: Wd[] = [];
  setup() {
    const p = this.part;
    this.cv = num(p, 'c', 100e-12); this.v1 = num(p, 'v1ma', 470); this.alpha = num(p, 'alpha', 30); this.rb = num(p, 'r_bulk', 1); this.eMax = num(p, 'e_max', 10);
    this.cap = new Cap2(this.n[0], this.n[1]);
  }
  get m() { return this.internal[0]; }
  /** i = 1 mA sign(v) (|v| / v1)^alpha and its derivative */
  iv(v: number): [number, number] {
    const a = Math.max(Math.abs(v), 1e-30), x = Math.min(this.alpha * Math.log(a / this.v1), 80), i = 1e-3 * Math.exp(x);
    return [i * Math.sign(v) + 1e-12 * v, this.alpha * i / a + 1e-12];
  }
  stampA(c: Ctx) { stG(c, this.n[0], this.m, 1 / this.rb); this.cap.stampA(c, this.cv); }
  stampZ(c: Ctx) { this.cap.stampZ(c, this.cv); }
  limitLoad(c: Ctx, _pred: boolean) {
    let v = nv(c, this.m) - nv(c, this.n[1]), lim = false;
    // limit the step in the conducting region to two exponential scales (v1 / alpha)
    const vt = this.v1 / this.alpha;
    if (Math.abs(v) > 0.9 * this.v1 && Math.abs(v - this.vlast) > 2 * vt) { v = this.vlast + 2 * vt * Math.sign(v - this.vlast); lim = true; }
    this.vlast = v;
    return lim;
  }
  xs: Float64Array | null = null;
  stampNL(c: Ctx) { this.xs = c.x; const v = this.vlast, [i, g] = this.iv(v); stG(c, this.m, this.n[1], g); stI(c, this.m, this.n[1], i - g * v); }
  converged(c: Ctx) { return Math.abs(nv(c, this.m) - nv(c, this.n[1]) - this.vlast) < 1e-3 * this.v1 / this.alpha; }
  accept(c0: Ctx) {
    // the energy, the pin currents and the capacitor's charge at the solution
    const c = solCtx(c0, this.xs), v = nv(c, this.m) - nv(c, this.n[1]), pw = v * this.iv(v)[0], h = c.t - (c.tp ?? c.t);
    if (!c.dc && h > 0) this.energy += 0.5 * (pw + this.pAcc) * h;
    this.pAcc = pw;
    if (!this.warned && this.energy > this.eMax) { this.warned = true; this.diags.push(rating(this.id, 'absorbed energy', this.energy, 'J', 'e_max', this.eMax, c.t)); }
    this.cap.accept(c0, this.cv);
    const i = (nv(c, this.n[0]) - nv(c, this.m)) / this.rb + this.cap.current();
    this.pinI = [i, -i];
  }
  lte(c: Ctx, o: LteRec) { this.cap.rec(c, o, this.cv); }
  snap() { return this.vlast; }
  unsnap(s: any) { this.vlast = s; }
  save() { return [this.energy, this.pAcc, this.warned ? 1 : 0]; }
  restore(s: any) { if (Array.isArray(s) && s.length >= 3) { [this.energy, this.pAcc] = [s[0], s[1]]; this.warned = s[2] !== 0; } }
  takeDiags() { const d = this.diags; this.diags = []; return d; }
  extra() { return { energy: this.energy }; }
}

/** prot.rs Crd: a current regulating diode */
class Crd extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  ip = 10e-3; vk = 2.5; vlast = 0; rev!: CLed;
  setup() {
    // Crd::update: ip and vk change in place, the reverse junction keeps its load point
    this.ip = num(this.part, 'ip', 10e-3); this.vk = num(this.part, 'vk', 2.5);
    if (!this.rev) this.rev = led(this.n[1], this.n[0], 0.7, 10e-3, 1.5);
  }
  iv(v: number): [number, number] {
    if (v <= 0) return [1e-9 * v, 1e-9];
    const t = Math.tanh(1.3 * v / this.vk), dt = 1.3 / this.vk * (1 - t * t), f = 1 + v / 1000;
    return [this.ip * t * f, this.ip * (dt * f + t / 1000)];
  }
  v(c: Ctx) { return nv(c, this.n[0]) - nv(c, this.n[1]); }
  limitLoad(c: Ctx, _pred: boolean) {
    let v = this.v(c), lim = false;
    // in regulation the curve is flat: move at most 1.5 knee voltages per iteration while the forward side is involved
    const step = 1.5 * this.vk;
    if ((v > 0 || this.vlast > 0) && Math.abs(v - this.vlast) > step) { v = this.vlast + step * Math.sign(v - this.vlast); lim = true; }
    // approach zero from above instead of jumping across it
    if (v <= 0 && this.vlast > 1e-3 * this.vk) { v = 0.1 * this.vlast; lim = true; }
    this.vlast = v;
    if (this.rev.limit(c)) lim = true;
    return lim;
  }
  xs: Float64Array | null = null;
  stampNL(c: Ctx) {
    this.xs = c.x;
    const v = this.vlast, [i, g] = this.iv(v), gg = Math.max(g, 1e-12);
    stG(c, this.n[0], this.n[1], gg); stI(c, this.n[0], this.n[1], i - gg * v);
    this.rev.stamp(c);
  }
  converged(c: Ctx) { return Math.abs(this.v(c) - this.vlast) <= 1e-6 + 1e-3 * this.vk && this.rev.converged(c); }
  accept(c0: Ctx) { const c = solCtx(c0, this.xs), i = this.iv(this.v(c))[0] - this.rev.current(c); this.pinI = [i, -i]; this.inReg = this.v(c) > this.vk ? 1 : 0; this.iNow = i; }
  iNow = 0; inReg = 0;
  snap() { return [this.vlast, this.rev.vd]; }
  unsnap(s: any) { [this.vlast, this.rev.vd] = s; }
  extra() { return { i: this.iNow, in_reg: this.inReg }; }
}

/** prot.rs Network for the diode variant tvs_bi: breakdown at +-bv behind rdyn, no forward region, cj0 across */
class TvsBi extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  cl!: Clamp; cap!: Cap2; cj = 100e-12;
  setup() {
    const p = this.part, bv = num(p, 'bv', 6.8);
    this.cl = new Clamp(this.n[0], this.n[1], bv, bv, num(p, 'rdyn', 0.5));
    this.cj = num(p, 'cj0', 100e-12);
    this.cap = new Cap2(this.n[0], this.n[1]);
  }
  stampA(c: Ctx) { if (this.cj > 0) this.cap.stampA(c, this.cj); }
  stampZ(c: Ctx) { if (this.cj > 0) this.cap.stampZ(c, this.cj); }
  stampNL(c: Ctx) { this.cl.stamp(c); }
  accept(c: Ctx) {
    if (this.cj > 0) this.cap.accept(c, this.cj);
    const i = this.cl.current(c) + (this.cj > 0 ? this.cap.current() : 0);
    this.pinI = [i, -i];
  }
  lte(c: Ctx, o: LteRec) { if (this.cj > 0) this.cap.rec(c, o, this.cj); }
  snap() { return null; }
  unsnap(_s: any) {}
}
DIODE_ALT.tvs_bi = TvsBi;

export const DEVICES: Record<string, DevCtor> = { scr: Thyristor, triac: Thyristor, diac: Thyristor, gdt: Thyristor, mov: Mov, crd: Crd };
export const DISCRETE: string[] = ['scr', 'triac', 'diac', 'gdt'];
/** prot.rs dc_info: every pin in one group */
export function dcGroups(part: BscPart): number[][] | null {
  return part.type in DEVICES ? [Array.from({ length: part.pins.length }, (_, i) => i)] : null;
}
