// igbt: crates/bs-engine/src/devices/semi.rs Igbt, line for line. A diode from the collector to an inner node (IS 1 pA, n
// from vce_sat, or through rce at ic_vce so the model passes the datasheet point with the channel's drop), then a level-1
// NMOS from that node (gate, emitter, bulk on the emitter) with vto = vth, kp, lambda 0.001 and the gate capacitance Cies -
// Cres (or cgs); Cres (or cgd) from the gate to the outer collector, Coes - Cres from collector to emitter; with fwd = 1 the
// co-packed diode emitter -> collector (fwd_vf at fwd_if, fwd_n, fwd_rs, fwd_tt); with tf > 0 the turn-off tail, a fraction
// tail_frac of what the channel current low-passed over tf has left over it, explicit in the accepted history. The diodes and
// the MOSFET are the JS engine's own (devices.ts), each the port of its Rust model.
import type { BscPart } from '../../types';
import { Dev, DEVICES as CORE, lossDev, VT, stI, nv, type Ctx, type LteRec, type ParamSpec } from '../devices';
import type { DevCtor } from './index';
import { num, has, Cap2 } from '../j1/common';
import { solCtx } from './common-b';

/** mos.rs STAMPS (devices.ts MOS_STAMPS): the 22 (row, column) entries of the MOSFET's stamp over d g s b d' s' */
const MOS_STAMPS: [number, number][] = [[0, 0], [1, 1], [2, 2], [3, 3], [4, 4], [5, 5], [0, 4], [1, 3], [1, 4], [1, 5], [2, 5], [3, 1], [3, 4], [3, 5], [4, 0], [4, 1], [4, 3], [4, 5], [5, 1], [5, 2], [5, 3], [5, 4]];
/** semi.rs IGBT_VGE_SAT: the gate voltage the datasheet states Vce(sat) at */
const IGBT_VGE_SAT = 15;
/** semi.rs igbt_channel_drop: the drain voltage of the level-1 channel carrying ic at Vge = 15 V (the triode root) */
function channelDrop(vth: number, kp: number, ic: number): number {
  const vov = IGBT_VGE_SAT - vth;
  if (vov <= 0 || kp <= 0) return 0;
  const f = (v: number) => kp * (vov * v - 0.5 * v * v) * (1 + 0.001 * v) - ic;
  if (f(vov) <= 0) return vov;
  let lo = 0, hi = vov;
  for (let k = 0; k < 100; k++) { const m = 0.5 * (lo + hi); if (f(m) > 0) hi = m; else lo = m; }
  return 0.5 * (lo + hi);
}
/** semi.rs igbt_diode: the collector diode's model */
function collectorDiode(p: BscPart): Record<string, number> {
  const vce = Math.max(num(p, 'vce_sat', 1.5), 0.3), rce = num(p, 'rce', 0), ic0 = num(p, 'ic_vce', 1);
  if (rce === 0 && ic0 === 1) return { is: 1e-12, n: Math.max(vce * 0.6 / (VT * Math.log(1 / 1e-12)), 0.5) };
  const ic = Math.max(ic0, 1e-9), vch = channelDrop(num(p, 'vth', 5), num(p, 'kp', 1), ic);
  const n = Math.max(Math.max(vce - ic * rce - vch, 0.2) / (VT * Math.log(ic / 1e-12)), 0.5);
  return { is: 1e-12, n, rs: Math.max(rce, 0), tt: 0 };
}
/** semi.rs igbt_fwd_diode: the co-packed diode (fwd = 1) */
function fwdDiode(p: BscPart): Record<string, number> | null {
  if (num(p, 'fwd', 0) === 0) return null;
  const vf = num(p, 'fwd_vf', 1.5), it = num(p, 'fwd_if', 1), rs = num(p, 'fwd_rs', 0.01), n = num(p, 'fwd_n', 1.2);
  const vj = Math.max(vf - it * rs, 0.05), is = it / (Math.exp(vj / (n * VT)) - 1);
  return { is, n, rs, tt: num(p, 'fwd_tt', 0) };
}
/** semi.rs igbt_caps: (cgs, cgd, cce), the datasheet cies / coes / cres winning over cgs / cgd */
function caps(p: BscPart): [number, number, number] {
  const cres = num(p, 'cres', 0), cies = num(p, 'cies', 0);
  const cgd = cres > 0 ? cres : has(p, 'cgd') ? num(p, 'cgd', 0) : 0;
  const cgs = cies > 0 ? Math.max(cies - cgd, 0) : has(p, 'cgs') ? num(p, 'cgs', 0) : 0;
  return [cgs, cgd, Math.max(num(p, 'coes', 0) - cgd, 0)];
}
/** semi.rs igbt_mos_part: the inner NMOS's parameters */
function mosParams(p: BscPart): Record<string, number> {
  const q: Record<string, number> = {};
  const [cgs] = caps(p), ds = num(p, 'cies', 0) > 0 || num(p, 'cres', 0) > 0;
  if (has(p, 'cgs') && !ds) q.cgs = p.p!.cgs; else if (cgs > 0) q.cgs = cgs;
  q.vto = num(p, 'vth', 5); q.kp = num(p, 'kp', 1); q.lambda = 0.001;
  return q;
}

interface Tail { tf: number; frac: number; s: number; iPrev: number; tPrev: number; last: number }

class Igbt extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  dio!: Dev; mos!: Dev; fwd: Dev | null = null; tail: Tail | null = null;
  cce: [Cap2, number] | null = null; cgc: [Cap2, number] | null = null;
  built = false; wired = false; xs: Float64Array | null = null;
  setup() {
    const p = this.part, sub = (type: string, q: Record<string, number>, k: number) => {
      const d = new CORE[type]({ id: p.id, type, pins: [], p: q } as unknown as BscPart, new Array(k).fill(0));
      d.init();
      return d;
    };
    const prev = this.built ? this.save() : null;
    this.dio = sub('diode', collectorDiode(p), 2);
    this.mos = sub('nmos', mosParams(p), 4);
    const f = fwdDiode(p);
    this.fwd = f ? sub('diode', f, 2) : null;
    const tf = num(p, 'tf', 0);
    this.tail = tf > 0 ? { tf, frac: Math.min(Math.max(num(p, 'tail_frac', 0.2), 0), 1), s: 0, iPrev: 0, tPrev: 0, last: 0 } : null;
    const [, cgd, cce] = caps(p);
    this.cce = cce > 0 ? [new Cap2(this.n[0], this.n[2]), cce] : null;
    this.cgc = cgd > 0 ? [new Cap2(this.n[1], this.n[0]), cgd] : null;
    // the inner node, then the collector diode's, the MOSFET's and the co-packed diode's internal nodes (semi.rs setup order)
    this.nInternal = 1 + this.dio.nInternal + this.mos.nInternal + (this.fwd ? this.fwd.nInternal : 0);
    this.wired = false;
    this.pinI = [0, 0, 0];
    if (prev) this.restore(prev);
    this.built = true;
  }
  /** the inner parts on their nodes once the engine numbered the internal ones */
  wire() {
    if (this.wired || !this.internal.length) return;
    const [c, g, e] = this.n, mid = this.internal[0];
    let k = 1;
    const take = (d: Dev) => { d.internal = this.internal.slice(k, k + d.nInternal); k += d.nInternal; };
    this.dio.n = [c, mid]; take(this.dio);
    this.mos.n = [mid, g, e, e]; take(this.mos);
    if (this.fwd) { this.fwd.n = [e, c]; take(this.fwd); }
    this.wired = true;
  }
  subs(): Dev[] { return this.fwd ? [this.dio, this.mos, this.fwd] : [this.dio, this.mos]; }
  /** semi.rs Mos::drain_current: the drain current from the last load's linearisation at x */
  drainI(c: Ctx): number {
    const m = this.mos as unknown as { sv: Float64Array; rhs: Float64Array; nodes6(): number[] };
    const n = m.nodes6();
    // the drain rows of MOS_STAMPS (rows 0 = d and 4 = d'): (0, 0), (0, 4) and (4, 0), (4, 1), (4, 3), (4, 4), (4, 5)
    let d0 = m.sv[0] * nv(c, n[0]) + m.sv[6] * nv(c, n[4]) - m.rhs[0];
    const d4 = m.sv[4] * nv(c, n[4]) + m.sv[14] * nv(c, n[0]) + m.sv[15] * nv(c, n[1]) + m.sv[16] * nv(c, n[3]) + m.sv[17] * nv(c, n[5]) - m.rhs[4];
    if (n[4] === n[0]) d0 += d4;
    return d0;
  }
  /** semi.rs Mos::pin_currents with three outputs (bulk on the emitter): from the last load's linearisation at x, the
   *  gate capacitor's current of the accepted point */
  mosPins(c: Ctx): [number, number, number] {
    const m = this.mos as unknown as { sv: Float64Array; rhs: Float64Array; nodes6(): number[]; cgsX: number; ccgs: { i: number } };
    const n = m.nodes6(), it = [0, 0, 0, 0, 0, 0];
    for (let k = 0; k < 22; k++) it[MOS_STAMPS[k][0]] += m.sv[k] * nv(c, n[MOS_STAMPS[k][1]]);
    for (let k = 0; k < 6; k++) it[k] -= m.rhs[k];
    const id = it[0] + (n[4] === n[0] ? it[4] : 0);
    let is = it[2] + (n[5] === n[2] ? it[5] : 0), ig = it[1];
    if (m.cgsX > 0) { ig += m.ccgs.i; is -= m.ccgs.i; }
    return [id, ig, is + it[3]];
  }
  /** semi.rs Diode::pin_currents: the junction current at x plus its charge current */
  diodeI(d: Dev, c: Ctx): number {
    const q = d as unknown as { ja(): number; j: { ig(v: number): [number, number] }; hasQ(): boolean; qs: { i: number } };
    const v = nv(c, q.ja()) - nv(c, d.n[1]);
    return q.j.ig(v)[0] + (q.hasQ() ? q.qs.i : 0);
  }
  tailNow(t: number, i: number) { const tl = this.tail!, dt = Math.max(t - tl.tPrev, 0); return tl.frac * Math.max((tl.s - i) * Math.exp(-dt / tl.tf), 0); }
  stampA(c: Ctx) {
    this.wire();
    for (const d of this.subs()) d.stampA(c);
    if (this.cce) this.cce[0].stampA(c, this.cce[1]);
    if (this.cgc) this.cgc[0].stampA(c, this.cgc[1]);
  }
  stampZ(c: Ctx) {
    for (const d of this.subs()) d.stampZ(c);
    if (this.cce) this.cce[0].stampZ(c, this.cce[1]);
    if (this.cgc) this.cgc[0].stampZ(c, this.cgc[1]);
  }
  stampNL(c: Ctx) {
    this.wire();
    this.xs = c.x;
    for (const d of this.subs()) d.stampNL(c);
    if (this.tail) {
      this.tail.last = c.dc ? 0 : this.tailNow(c.t, this.drainI(c));
      if (this.tail.last !== 0) stI(c, this.n[0], this.n[2], this.tail.last);
    }
  }
  limitLoad(c: Ctx, pred: boolean) { this.wire(); let l = false; for (const d of this.subs()) if (d.limitLoad(c, pred)) l = true; return l; }
  converged(c: Ctx) { return this.subs().every(d => d.converged(c)); }
  accept(c: Ctx) {
    if (this.tail) {
      // the tail's filter at the solution
      const tl = this.tail, i = this.drainI(solCtx(c, this.xs)), dt = c.t - tl.tPrev;
      tl.s = c.dc || dt <= 0 ? i : i + (tl.s - i) * Math.exp(-dt / tl.tf);
      tl.iPrev = i; tl.tPrev = c.t;
    }
    // the inner parts take their states at the solution; the pin currents are semi.rs pin_currents there too
    for (const d of this.subs()) d.accept(c);
    const cs = solCtx(c, this.xs), out = [0, 0, 0], om = this.mosPins(cs);
    out[0] = this.diodeI(this.dio, cs); out[1] = om[1]; out[2] = om[2];
    if (this.fwd) { const i = this.diodeI(this.fwd, cs); out[2] += i; out[0] -= i; }
    if (this.tail) { out[0] += this.tail.last; out[2] -= this.tail.last; }
    if (this.cce) { this.cce[0].accept(c, this.cce[1]); const i = this.cce[0].current(); out[0] += i; out[2] -= i; }
    if (this.cgc) { this.cgc[0].accept(c, this.cgc[1]); const i = this.cgc[0].current(); out[1] += i; out[0] -= i; }
    this.pinI = out;
  }
  lte(c: Ctx, o: LteRec) {
    for (const d of this.subs()) d.lte(c, o);
    if (this.cce) this.cce[0].rec(c, o, this.cce[1]);
    if (this.cgc) this.cgc[0].rec(c, o, this.cgc[1]);
  }
  snap() { return this.subs().map(d => d.snap()); }
  unsnap(s: any) { this.subs().forEach((d, k) => d.unsnap(s[k])); }
  save() {
    const cs = (x: [Cap2, number] | null) => (x ? [x[0].s.v, x[0].s.i, x[0].s.q2] : null);
    return { d: this.subs().map(d => d.save()), t: this.tail ? [this.tail.s, this.tail.iPrev, this.tail.tPrev] : null, cce: cs(this.cce), cgc: cs(this.cgc) };
  }
  restore(s: any) {
    if (!s || !Array.isArray(s.d)) return;
    this.subs().forEach((d, k) => { if (s.d[k] !== undefined) d.restore(s.d[k]); });
    if (this.tail && Array.isArray(s.t)) [this.tail.s, this.tail.iPrev, this.tail.tPrev] = s.t;
    const cr = (x: [Cap2, number] | null, v: any) => { if (x && Array.isArray(v)) [x[0].s.v, x[0].s.i, x[0].s.q2] = v; };
    cr(this.cce, s.cce); cr(this.cgc, s.cgc);
  }
}

// (loss_model = 1: the ideal switch with losses, ../loss.ts)
const IgbtOrLoss = function (part: BscPart, n: number[]) { return lossDev(part, n) ?? new Igbt(part, n); } as unknown as DevCtor;
export const DEVICES: Record<string, DevCtor> = { igbt: IgbtOrLoss };
export const DISCRETE: string[] = [];
/** checks.rs dc_info: collector, gate and emitter in one group (as npn / pnp) */
export function dcGroups(part: BscPart): number[][] | null {
  return part.type === 'igbt' ? [[0, 1, 2]] : null;
}
