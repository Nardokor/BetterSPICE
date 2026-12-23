// VDMOS: the vertical power MOSFET of crates/bs-engine/src/devices/semi/vdmos.rs (ngspice vdmos: vdmosset.c defaults,
// vdmostemp.c VDMOStempUpdate, vdmosload.c, vdmosconv.c, devsup.c DevCapVDMOS) with the datasheet fits of datasheet.rs
// (Rds(on) sets KP or RD, rds_t sets TRD1 / TRD2, qg sets CGS / CGDMIN / CGDMAX / A), line for line. VTO, KP, LAMBDA,
// THETA, MTRIODE, KSUBTHRES / SUBSHIFT weak inversion, RD / RS / RG (internal nodes), RDS, RQ / VQ quasi-saturation, the
// CGS / CGDMIN / CGDMAX / A gate charges, the body diode (IS, N, RB, CJO, VJ, M, FC, TT, BV / IBV / NBV, EG, XTI, TM1 / TM2,
// TTT1 / TTT2, TRB1 / TRB2) and the temperature model. A part of type nmos or pmos runs it with variant vdmos or vdmos = 1
// (semi.rs mosfet); devices.ts builds every other MOSFET.
import type { BscPart } from '../../types';
import { Dev, nv, at, ag0, recState, fetlim, limvds, CONV, MOS_ALT, type Ctx, type LteRec, type ParamSpec } from '../devices';
import { pnjlimL } from '../solver';
import type { DevCtor } from './index';
import { partNum } from '../../format';
import { cgdCharge, devcap } from '../cgdCurve';

const CHARGE = 1.6021766208e-19, BOLTZ = 1.38064852e-23, KOQ = BOLTZ / CHARGE, CTOK = 273.15, REFTEMP = 27 + CTOK, EPSMIN = 1e-28;

/** semi.rs Pr with datasheet.rs solve for a VDMOS: the part's numeric keys by lower-case name ("given" = present), then
 *  vdmos_pre, mosfet, vdmos_fit */
export function vdmosPr(part: BscPart): Map<string, number> {
  const m = new Map<string, number>();
  for (const [k0, v] of Object.entries(part.p ?? {})) {
    if (v === null || v === undefined || (typeof v === 'string' && !v.trim()) || Array.isArray(v)) continue;
    const x = partNum(v, NaN);
    if (Number.isNaN(x)) continue;
    const k = k0.toLowerCase();
    if (!m.has(k)) m.set(k, x);
  }
  const g = (ks: string[]) => { for (const k of ks) if (m.has(k)) return m.get(k)!; return undefined; };
  const or = (ks: string[], d: number) => g(ks) ?? d;
  const pmos = part.type === 'pmos', ty = pmos ? -1 : 1;
  // vdmos_pre: RD takes half of the datasheet Rds(on) when a temperature curve is given and RD is not
  if (part.p?.rds_t !== undefined && g(['rd']) === undefined && g(['texp0', 'trd1', 'trd2']) === undefined) {
    const r1 = g(['rdson']);
    if (r1 !== undefined && r1 > 0) { const rs = or(['rs'], 0); if (points(part, 'rds_t').length && r1 > rs) m.set('rd', 0.5 * (r1 - rs)); }
  }
  // mosfet: Rds(on) at vgs_rds sets KP, or RD when KP is given (a second Rds(on) sets VTO)
  const r1 = g(['rdson']);
  if (r1 !== undefined && r1 > 0) {
    const rd = or(['rd'], 0), rs = or(['rs'], 0), v1 = Math.abs(or(['vgs_rds'], 10)), v2 = Math.abs(or(['vgs_rds2'], 4.5));
    const c1 = Math.max(r1 - rd - rs, 1e-9), r2 = g(['rdson2']), c2 = r2 !== undefined ? Math.max(r2 - rd - rs, 1e-9) : undefined;
    let vto = g(['vto', 'vt0', 'vth0']);
    if (vto !== undefined) vto = Math.abs(vto);
    else if (c2 !== undefined && c2 > c1 && v1 > v2) { const v = (c1 * v1 - c2 * v2) / (c1 - c2); if (v > 0 && v < v2) { vto = v; m.set('vto', pmos ? -v : v); } }
    const vgst = v1 - (vto ?? 3);
    if (vgst > 0) {
      // the multiplier is mult (on the VDMOS m is the body diode's grading coefficient), W / L is 1
      const mult = or(['mult'], 1), theta = or(['theta'], 0), kp0 = g(['kp']);
      let done = false;
      if (kp0 !== undefined && kp0 > 0) { const rdNew = r1 - rs - (1 + theta * vgst) / (kp0 * vgst * mult); if (rdNew >= 0 && Number.isFinite(rdNew)) { m.set('rd', rdNew); done = true; } }
      if (!done) { const kp = (1 + theta * vgst) / (c1 * vgst * mult); if (Number.isFinite(kp) && kp > 0) m.set('kp', kp); }
    }
  }
  rdsTFit(part, m, g, or, ty);
  qgFit(part, m, g, or);
  return m;
}
/** curve.rs points: [x, y] pairs sorted by x, a repeated x keeping its last y */
function points(part: BscPart, key: string): [number, number][] {
  const a = part.p?.[key];
  if (!Array.isArray(a)) return [];
  const v = a.filter(q => Array.isArray(q) && typeof q[0] === 'number' && typeof q[1] === 'number' && Number.isFinite(q[0]) && Number.isFinite(q[1])).map(q => [q[0], q[1]] as [number, number]);
  v.sort((p, q) => p[0] - q[0]);
  const out: [number, number][] = [];
  for (const q of v) { const l = out[out.length - 1]; if (l && l[0] === q[0]) out[out.length - 1] = q; else out.push(q); }
  return out;
}
/** curve.rs Curve::at on linear axes */
function curveAt(pts: [number, number][], x: number): number {
  const n = pts.length;
  if (!n) return NaN;
  if (x <= pts[0][0]) return pts[0][1];
  if (x >= pts[n - 1][0]) return pts[n - 1][1];
  let k = 1;
  while (pts[k][0] < x) k++;
  const [x0, y0] = pts[k - 1], [x1, y1] = pts[k];
  return y0 + (x - x0) / (x1 - x0) * (y1 - y0);
}
type G = (ks: string[]) => number | undefined;
type Or = (ks: string[], d: number) => number;
/** datasheet.rs rds_t_fit: TRD1 and TRD2 from the Rds(on) against Tj curve, carried by RD */
function rdsTFit(part: BscPart, m: Map<string, number>, g: G, or: Or, ty: number) {
  const cv = points(part, 'rds_t');
  if (!cv.length || g(['texp0', 'trd1', 'trd2']) !== undefined) return;
  const mult = or(['mult'], 1), rd = or(['rd'], 0) / mult;
  if (rd <= 0) return;
  const tnom = g(['tnom', 'tref']) ?? 27;
  const L = { kp: or(['kp'], 15 + 5 * ty), m: mult, vgs: Math.abs(or(['vgs_rds'], 10)), ty, vth0: g(['vto', 'vt0', 'vth0']) ?? 3 * ty, tcvth: or(['tcvth', 'vtotc'], 0), mu: or(['mu', 'bex'], -1.5), theta: or(['theta'], 0), rs: or(['rs'], 0), trs1: or(['trs1'], 0), trs2: or(['trs2'], 0), tnomk: tnom + CTOK };
  const channel = (dt: number) => { const ratio = (L.tnomk + dt) / L.tnomk, tvth = L.vth0 + L.tcvth * dt, vgst = L.vgs - L.ty * tvth; return vgst <= 0 ? null : (1 + L.theta * vgst) / (L.kp * L.m * Math.pow(ratio, L.mu) * vgst); };
  const source = (dt: number) => L.rs / L.m * (1 + L.trs1 * dt + L.trs2 * dt * dt);
  const ch0 = channel(0);
  if (ch0 === null) return;
  const r0 = ch0 + source(0) + rd, c0 = curveAt(cv, tnom);
  if (!(c0 > 0)) return;
  let s2 = 0, s3 = 0, s4 = 0, b1 = 0, b2 = 0, n = 0;
  for (const [t, c] of cv) {
    const dt = t - tnom;
    if (Math.abs(dt) < 1e-9 || !(c > 0)) continue;
    const ch = channel(dt);
    if (ch === null) continue;
    const y = (r0 * c / c0 - ch - source(dt) - rd) / rd, d2 = dt * dt, d3 = dt * dt * dt;
    s2 += d2; s3 += d3; s4 += d2 * d2; b1 += dt * y; b2 += d2 * y; n++;
  }
  if (n === 0) return;
  const det = s2 * s4 - s3 * s3;
  const [a, b] = n >= 2 && det > 1e-12 * s2 * s4 ? [(b1 * s4 - b2 * s3) / det, (s2 * b2 - s3 * b1) / det] : [b1 / s2, 0];
  if (Number.isFinite(a) && Number.isFinite(b)) { if (!m.has('trd1')) m.set('trd1', a); if (!m.has('trd2')) m.set('trd2', b); }
}
/** datasheet.rs bisect: geometric bisection of f(x) = 0 on [lo, hi] */
function bisect(lo: number, hi: number, f: (x: number) => number, increasing: boolean): number {
  for (let k = 0; k < 100; k++) { const mid = Math.sqrt(lo * hi); if ((f(mid) > 0) === increasing) hi = mid; else lo = mid; }
  return Math.sqrt(lo * hi);
}
/** datasheet.rs qg_fit: CGS, CGDMIN, CGDMAX and A from the gate-charge curve */
function qgFit(part: BscPart, m: Map<string, number>, g: G, or: Or) {
  const pts = points(part, 'qg');
  if (pts.length < 3 || g(['cgs', 'cgdmax', 'a']) !== undefined) return;
  const [q0, v0] = pts[0], dq1 = pts[1][0] - q0, dv1 = pts[1][1] - v0;
  if (!(dv1 > 0 && dq1 > 0)) return;
  let c1 = dq1 / dv1;
  const cap = (k: number) => { const dq = pts[k + 1][0] - pts[k][0], dv = pts[k + 1][1] - pts[k][1]; return dv <= 1e-12 ? Infinity : dq / dv; };
  const plateau: number[] = [];
  for (let k = 1; k < pts.length - 1; k++) if (cap(k) > 4 * c1) plateau.push(k);
  if (!plateau.length) return;
  const ia = plateau[0], il = plateau[plateau.length - 1];
  if (il + 1 >= pts.length - 1 || plateau.length !== il - ia + 1) return;
  const ib = il + 1, qp = pts[ib][0] - pts[ia][0], vp = 0.5 * (pts[ia][1] + pts[ib][1]);
  const [qEnd, vEnd] = pts[pts.length - 1];
  if (ia > 1) c1 = (pts[ia][0] - q0) / (pts[ia][1] - v0);
  const vds = Math.abs(or(['qg_vds'], 48)), vdsOn = Math.abs(or(['qg_id'], 0)) * or(['rdson'], 0);
  const givenMin = g(['cgdmin']) !== undefined, cmin = g(['cgdmin', 'crss']) ?? 2e-11;
  if (!(cmin > 0 && cmin < 0.9 * c1)) return;
  const cgs = c1 - cmin;
  const qpOf = (cmax: number, a: number) => cgdCharge(vp - vdsOn, vds, cmin, cmax, a) - cgdCharge(vp - vds, vds, cmin, cmax, a);
  const aOf = (cmax: number) => bisect(1e-4, 1e4, a => qpOf(cmax, a) - qp, false);
  const endOf = (cmax: number) => cgs * vEnd + cgdCharge(vEnd - vdsOn, vds, cmin, cmax, aOf(cmax)) - qEnd;
  const cmax = bisect(cmin * 1.0001, 1e3 * c1, endOf, true), a = aOf(cmax);
  if (Number.isFinite(cmax) && Number.isFinite(a) && cgs > 0) {
    for (const [k, v] of [['cgs', cgs], ['cgdmin', cmin], ['cgdmax', cmax], ['a', a]] as [string, number][]) {
      if (k === 'cgdmin' && givenMin) continue;
      if (!m.has(k)) m.set(k, v);
    }
  }
}

/** vdmos.rs VdmosModel::from_part */
function model(part: BscPart) {
  const r = vdmosPr(part);
  const g = (ks: string[]) => { for (const k of ks) if (r.has(k)) return r.get(k)!; return undefined; };
  const or = (ks: string[], d: number) => g(ks) ?? d;
  return {
    pmos: part.type === 'pmos', vto: g(['vto', 'vth0']), kp: g(['kp']), phi: or(['phi'], 0.6), lambda: or(['lambda'], 0), theta: or(['theta'], 0),
    rd: or(['rd'], 0), rs: or(['rs'], 0), rg: or(['rg'], 0), rds: g(['rds']), rq: g(['rq']), vq: g(['vq']), mtriode: or(['mtriode'], 1),
    subshift: or(['subshift'], 0), ksubthres: or(['ksubthres'], 0.1), cgdmin: or(['cgdmin'], 2e-11), cgdmax: or(['cgdmax'], 2e-9), a: or(['a'], 1), cgs: or(['cgs'], 1.4e-9),
    is: Math.max(or(['is'], 1e-14), EPSMIN), n: or(['n'], 1), rb: or(['rb'], 0), cjo: or(['cjo', 'cj0', 'cj'], 5e-10), vj: or(['vj'], 0.8), mj: or(['m', 'mj'], 0.5),
    fc: Math.min(or(['fc'], 0.5), 0.95), tt: or(['tt'], 0), bv: g(['bv']), ibv: or(['ibv'], 1e-10), nbv: or(['nbv'], 1), eg: Math.max(or(['eg'], 1.11), 0.1), xti: or(['xti'], 3),
    mu: or(['mu', 'bex'], -1.5), tcvth: or(['tcvth', 'vtotc'], 0), texp0: g(['texp0']), texp1: or(['texp1'], 0.3),
    trd1: or(['trd1'], 0), trd2: or(['trd2'], 0), trg1: or(['trg1'], 0), trg2: or(['trg2'], 0), trs1: or(['trs1'], 0), trs2: or(['trs2'], 0), trb1: or(['trb1'], 0), trb2: or(['trb2'], 0),
    tksubthres1: or(['tksubthres1'], 0), tksubthres2: or(['tksubthres2'], 0), tm1: or(['tm1'], 0), tm2: or(['tm2'], 0), ttt1: or(['ttt1'], 0), ttt2: or(['ttt2'], 0),
    mult: or(['mult'], 1), tnom: (x => x === undefined ? undefined : x + CTOK)(g(['tnom', 'tref'])), temp: (x => x === undefined ? undefined : x + CTOK)(g(['temp'])), dtemp: or(['dtemp'], 0),
  };
}
type Md = ReturnType<typeof model>;

/** vdmostemp.c VDMOStempUpdate (vdmos.rs temp_update) */
function tempUpdate(md: Md, reltol: number) {
  const ty = md.pmos ? -1 : 1, m = md.mult;
  const tnom = md.tnom ?? REFTEMP, tj = md.temp ?? REFTEMP + md.dtemp;
  const fact1 = tnom / REFTEMP, vtnom = tnom * KOQ, kt1 = BOLTZ * tnom;
  const egfet1 = 1.16 - (7.02e-4 * tnom * tnom) / (tnom + 1108);
  const arg1 = -egfet1 / (kt1 + kt1) + 1.1150877 / (BOLTZ * (REFTEMP + REFTEMP));
  const pbfact1 = -2 * vtnom * (1.5 * Math.log(fact1) + CHARGE * arg1);
  const xfc = Math.log(1 - md.fc), dt = tj - tnom, ratio = tj / tnom;
  const kp = md.kp ?? 15 + 5 * ty, vth0 = md.vto ?? 3 * ty;
  const beta = kp * m * Math.pow(ratio, md.mu), tvth = vth0 + md.tcvth * dt;
  const tksub = md.ksubthres * (1 + md.tksubthres1 * dt + md.tksubthres2 * dt * dt);
  const rd0 = md.texp0 !== undefined ? md.rd / m * Math.pow(ratio, md.texp0) : md.rd / m * (1 + md.trd1 * dt + md.trd2 * dt * dt);
  const gg = md.rg > 0 ? m / md.rg / (1 + md.trg1 * dt + md.trg2 * dt * dt) : 0;
  const gs = md.rs > 0 ? m / md.rs / (1 + md.trs1 * dt + md.trs2 * dt * dt) : 0;
  const rq = md.rq !== undefined ? md.rq / m * Math.pow(ratio, md.texp1) : 0;
  const vt = tj * KOQ, fact2 = tj / REFTEMP, kt = tj * BOLTZ;
  const egfet = 1.16 - (7.02e-4 * tj * tj) / (tj + 1108);
  const arg = -egfet / (kt + kt) + 1.1150877 / (BOLTZ * (REFTEMP + REFTEMP));
  const pbfact = -2 * vt * (1.5 * Math.log(fact2) + CHARGE * arg);
  // body diode
  const factor = 1 + md.tm1 * dt + md.tm2 * dt * dt, tgrad = md.mj * factor;
  const pbo = (md.vj - pbfact1) / fact1, gmaold = (md.vj - pbo) / pbo;
  let tcj = m * md.cjo / (1 + tgrad * (400e-6 * (tnom - REFTEMP) - gmaold));
  let tpot = pbfact + fact2 * pbo;
  const gmanew = (tpot - pbo) / pbo;
  tcj *= 1 + tgrad * (400e-6 * (tj - REFTEMP) - gmanew);
  const vte = md.n * vt, a1 = (tj / tnom - 1) * md.eg / vte, a2 = md.xti / md.n * Math.log(tj / tnom);
  const tsat = m * md.is * Math.exp(a1 + a2);
  const tf1 = tpot * (1 - Math.exp((1 - tgrad) * xfc)) / (1 - tgrad);
  let tdepcap = md.fc * tpot;
  const tvcrit = vte * Math.log(vte / (Math.SQRT2 * tsat));
  if (tdepcap > 2.5) { tpot = 2.5 / md.fc; tdepcap = md.fc * tpot; }
  let tbv: number | undefined;
  if (md.bv !== undefined) {
    const tb = Math.abs(md.bv), cbv = md.ibv;
    if (cbv < tsat * tb / vt) tbv = tb;
    else {
      const tol = reltol * cbv;
      let xbv = tb - md.nbv * vt * Math.log(1 + cbv / tsat);
      for (let k = 0; k < 25; k++) {
        xbv = tb - md.nbv * vt * Math.log(cbv / tsat + 1 - xbv / vt);
        const xcbv = tsat * (Math.exp((tb - xbv) / (md.nbv * vt)) - 1 + xbv / vt);
        if (Math.abs(xcbv - cbv) <= tol) break;
      }
      tbv = xbv;
    }
  }
  const ttt = md.tt * (1 + md.ttt1 * dt + md.ttt2 * dt * dt);
  const gb0 = md.rb > 0 ? m / md.rb : 0, gbpr = gb0 / (1 + md.trb1 * dt + md.trb2 * dt * dt);
  const gdsr = md.rds !== undefined && md.rds > 0 ? m / md.rds : 1e-15;
  return { vt, beta, tvth, tksub, rd0, rq, gg, gs, gds: gdsr, cgdmin: m * md.cgdmin, cgdmax: m * md.cgdmax, cgs: m * md.cgs, tgrad, tcj, tpot, tsat, tf1, tdepcap, tvcrit, tbv,
    ttt, gbpr, tf2: Math.exp((1 + tgrad) * xfc), tf3: 1 - md.fc * (1 + tgrad), reltol };
}

// terminals: d g s d' g' s' r' (body diode anode)
const TD = 0, TG = 1, TS = 2, TDP = 3, TGP = 4, TSP = 5, TRP = 6;
const STAMPS: [number, number][] = [[TD, TD], [TG, TG], [TS, TS], [TDP, TDP], [TSP, TSP], [TGP, TGP], [TG, TGP], [TD, TDP], [TGP, TG], [TGP, TDP], [TGP, TSP], [TS, TSP], [TDP, TD], [TDP, TGP], [TDP, TSP],
  [TSP, TGP], [TSP, TS], [TSP, TDP], [TD, TS], [TS, TD], [TRP, TRP], [TS, TRP], [TD, TRP], [TRP, TS], [TRP, TD],
  // quasi-saturation small-signal terms: d'-s and d-s
  [TDP, TS], [TD, TS]];

/** one integration state as engine.rs States keeps it (devices.ts QSt): q0, c0 of the present load, q1, c1 of the last
 *  accepted point, q2 one before */
class QSt {
  q0 = 0; c0 = 0; q1 = 0; c1 = 0; q2 = 0;
  integ(c: Ctx, q: number): number {
    this.q0 = q;
    if (c.dc) { this.c0 = 0; return 0; }
    const cq = c.gear ? c.gear[0] * q + c.gear[1] * this.q1 + c.gear[2] * this.q2 : ag0(c) * (q - this.q1) - (c.trap ? this.c1 : 0);
    this.c0 = cq;
    return cq;
  }
  accept() { this.q2 = this.q1; this.q1 = this.q0; this.c1 = this.c0; }
}

class Vdmos extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  md!: Md; T!: ReturnType<typeof tempUpdate>; ty = 1;
  n7 = [0, 0, 0, 0, 0, 0, 0];
  vgs = 0; vds = 0; von = 0; cd = 0; gm = 0; gds = 0; mode = 1; vd = 0; dcd = 0; dgd = 0; cap = [0, 0];
  vgs1 = 0; vds1 = 0; cap1 = [0, 0];
  qs = [new QSt(), new QSt(), new QSt()];
  sv = new Float64Array(27); rhs = new Float64Array(7);
  private started = false;
  setup() {
    this.md = model(this.part);
    this.ty = this.md.pmos ? -1 : 1;
    this.T = tempUpdate(this.md, CONV.reltol);
    this.nInternal = (this.md.rd > 0 ? 1 : 0) + (this.md.rg > 0 ? 1 : 0) + (this.md.rs > 0 ? 1 : 0) + (this.md.rb > 0 ? 1 : 0);
    if (!this.started) { this.von = this.ty * this.T.tvth; this.started = true; }
  }
  /** d g s d' g' s' r' as nodes of this engine (the internal ones behind RD, RG, RS, RB, vdmos.rs setup) */
  nodes7() {
    const n = this.n, o = this.n7, md = this.md;
    let k = 0;
    o[0] = n[0]; o[1] = n[1]; o[2] = n[2];
    o[3] = md.rd > 0 ? this.internal[k++] : n[0];
    o[4] = md.rg > 0 ? this.internal[k++] : n[1];
    o[5] = md.rs > 0 ? this.internal[k++] : n[2];
    o[6] = md.rb > 0 ? this.internal[k++] : n[2];
    return o;
  }
  /** (vgs, vds, vd) in the n-type frame: at g' s', d' s', and the body diode r' - d */
  volts(c: Ctx): [number, number, number] {
    const [d, , , dp, gp, sp, rp] = this.nodes7(), t = this.ty;
    return [t * (nv(c, gp) - nv(c, sp)), t * (nv(c, dp) - nv(c, sp)), t * (nv(c, rp) - nv(c, d))];
  }
  /** vdmos.rs refresh: a changed reltol re-solves the breakdown voltage */
  refresh() { if (CONV.reltol !== this.T.reltol && this.md.bv !== undefined) this.T = tempUpdate(this.md, CONV.reltol); }
  limitLoad(c: Ctx, pred: boolean) {
    this.refresh();
    const ty = this.ty, T = this.T, md = this.md;
    let [vgs, vds, vd] = this.volts(c);
    if (pred) { this.vgs = vgs; this.vds = vds; this.vd = vd; }
    let vgd = vgs - vds;
    const vgdo = this.vgs - this.vds, von = ty * this.von;
    if (this.vds >= 0) { vgs = fetlim(vgs, this.vgs, von); vds = vgs - vgd; vds = limvds(vds, this.vds); }
    else { vgd = fetlim(vgd, vgdo, von); vds = vgs - vgd; vds = -limvds(-vds, -this.vds); vgs = vgd + vds; }
    // body diode limiting
    const vte = md.n * T.vt, vtebrk = md.nbv * T.vt;
    let lim: boolean;
    if (md.bv !== undefined && T.tbv !== undefined && vd < Math.min(0, -T.tbv + 10 * vtebrk)) {
      const [v2, l] = pnjlimL(-(vd + T.tbv), -(this.vd + T.tbv), vtebrk, T.tvcrit);
      vd = -(v2 + T.tbv); lim = l;
    } else { const [v2, l] = pnjlimL(vd, this.vd, vte, T.tvcrit); vd = v2; lim = l; }
    this.vgs = vgs; this.vds = vds; this.vd = vd;
    return lim;
  }
  stampNL(c: Ctx) {
    this.refresh();
    const ty = this.ty, T = this.T, md = this.md, gmin = 1e-12;
    const vgs = this.vgs, vds = this.vds, vd = this.vd, vgd = vgs - vds;
    const mode = vds >= 0 ? 1 : -1;
    // drain current (vdmosload.c)
    const von = T.tvth * ty, vgst0 = (mode > 0 ? vgs : vgd) - von, vdsat = Math.max(vgst0, 0);
    const slope = T.tksub, mtr = md.mtriode, vdss = vds * mtr * mode, t0 = 1 + md.lambda * vds, t1 = 1 + md.theta * vdsat, beta = T.beta;
    const betap = beta * t0 / t1, dbetapdvgs = -beta * md.theta * t0 / (t1 * t1), dbetapdvds = beta * md.lambda / t1;
    const t2 = Math.exp((vgst0 - md.subshift) / slope), vgst = slope * Math.log(1 + t2), dvgstdvgs = t2 / (t2 + 1);
    let cdrain: number, gm: number, gds: number;
    if (vgst <= vdss) {
      cdrain = betap * vgst * vgst * 0.5;
      gm = betap * vgst * dvgstdvgs + 0.5 * dbetapdvgs * vgst * vgst;
      gds = 0.5 * dbetapdvds * vgst * vgst;
    } else {
      cdrain = betap * vdss * (vgst - 0.5 * vdss);
      gm = betap * vdss * dvgstdvgs + vdss * dbetapdvgs * (vgst - 0.5 * vdss);
      gds = vdss * dbetapdvds * (vgst - 0.5 * vdss) + betap * mtr * (vgst - 0.5 * vdss) - 0.5 * vdss * betap * mtr;
    }
    const cd = mode * cdrain;
    // drain resistance with quasi saturation
    const n = this.nodes7(), dn = n[TD], sn = n[TS];
    let gdrain = 0, gdq = 0;
    const vdsx = nv(c, dn) - nv(c, sn), vrd = nv(c, dn) - nv(c, n[TDP]);
    if (md.rq !== undefined && md.vq !== undefined && mode === 1) {
      const vdsn = ty * vdsx, vqa = Math.abs(md.vq), rd = T.rd0 + T.rq * (vdsn / (vdsn + vqa));
      if (rd > 0) {
        const vqs = vdsn + vqa, drdDvdsn = T.rq * vqa / (vqs * vqs);
        gdrain = 1 / rd + gmin; gdq = -ty * vrd * drdDvdsn / (rd * rd);
      } else gdrain = 1 / T.rd0;
    } else if (T.rd0 > 0) gdrain = 1 / T.rd0;
    // gate charges, half from this point and half from the last accepted one
    const [cgsH, cgdH] = devcap(vgd, T.cgdmin, T.cgdmax, md.a, T.cgs);
    this.cap[0] = cgsH; this.cap[1] = cgdH;
    const dc = !!c.dc, a0 = dc ? 0 : ag0(c);
    const caps = dc ? [2 * cgsH, 2 * cgdH] : [cgsH + this.cap1[0], cgdH + this.cap1[1]];
    const vs = [vgs, vgd], vs1 = [this.vgs1, this.vgs1 - this.vds1], gc = [0, 0], ceq = [0, 0];
    for (let k = 0; k < 2; k++) {
      const q = dc ? vs[k] * caps[k] : (vs[k] - vs1[k]) * caps[k] + this.qs[k].q1;
      const cq = this.qs[k].integ(c, q);
      gc[k] = a0 * caps[k]; ceq[k] = cq - gc[k] * vs[k];
    }
    const [gcgs, gcgd] = gc, [ceqgs, ceqgd] = ceq;
    // body diode
    const vte = md.n * T.vt, vtebrk = md.nbv * T.vt;
    let cdb: number, gdb: number;
    if (vd >= -3 * vte) { const evd = Math.exp(vd / vte); cdb = T.tsat * (evd - 1); gdb = T.tsat * evd / vte; }
    else if (md.bv === undefined || vd >= -(T.tbv as number)) { const a = 3 * vte / (vd * Math.E), a3 = a * a * a; cdb = -T.tsat * (1 + a3); gdb = T.tsat * 3 * a / vd; }
    else { const evrev = Math.exp(-((T.tbv as number) + vd) / vtebrk); cdb = -T.tsat * evrev; gdb = T.tsat * evrev / vtebrk; }
    let dcd = cdb + gmin * vd, dgd = gdb + gmin;
    {
      const czero = T.tcj;
      let dq: number, dcap: number;
      if (vd < T.tdepcap) { const arg = 1 - vd / T.tpot, sarg = Math.exp(-T.tgrad * Math.log(arg)); dq = T.tpot * czero * (1 - arg * sarg) / (1 - T.tgrad); dcap = czero * sarg; }
      else { const czof2 = czero / T.tf2; dq = czero * T.tf1 + czof2 * (T.tf3 * (vd - T.tdepcap) + (T.tgrad / (T.tpot + T.tpot)) * (vd * vd - T.tdepcap * T.tdepcap)); dcap = czof2 * (T.tf3 + T.tgrad * vd / T.tpot); }
      const q = T.ttt * cdb + dq, cc = T.ttt * gdb + dcap;
      const cq = this.qs[2].integ(c, q);
      dgd += a0 * cc; dcd += cq;
    }
    this.von = ty * von; this.cd = cd; this.gm = gm; this.gds = gds; this.mode = mode; this.dcd = dcd; this.dgd = dgd;
    const xnrm = mode >= 0 ? 1 : 0, xrev = mode >= 0 ? 0 : 1, cdreq = mode >= 0 ? ty * (cdrain - gds * vds - gm * vgs) : -ty * (cdrain - gds * (-vds) - gm * vgd);
    const rhs = this.rhs;
    rhs.fill(0);
    rhs[TGP] -= ty * (ceqgs + ceqgd);
    rhs[TDP] += -cdreq + ty * ceqgd;
    rhs[TSP] += cdreq + ty * ceqgs;
    // quasi-saturation: the d(Ird) / d(vds) term in the Jacobian
    rhs[TD] += gdq * vdsx; rhs[TDP] -= gdq * vdsx;
    const cdeq = ty * (dcd - dgd * vd);
    rhs[TD] += cdeq; rhs[TRP] -= cdeq;
    const gg = T.gg, gs = T.gs, gdsr = T.gds, gb = T.gbpr, sv = this.sv;
    sv[0] = gdrain + gdsr + dgd; sv[1] = gg; sv[2] = gs + gdsr + gb; sv[3] = gdrain + gds + xrev * gm + gcgd; sv[4] = gs + gds + xnrm * gm + gcgs; sv[5] = gg + gcgd + gcgs;
    sv[6] = -gg; sv[7] = -gdrain; sv[8] = -gg; sv[9] = -gcgd; sv[10] = -gcgs; sv[11] = -gs; sv[12] = -gdrain; sv[13] = (xnrm - xrev) * gm - gcgd; sv[14] = -gds - xnrm * gm;
    sv[15] = -(xnrm - xrev) * gm - gcgs; sv[16] = -gs; sv[17] = -gds - xrev * gm; sv[18] = -gdsr; sv[19] = -gdsr; sv[20] = dgd + gb; sv[21] = -gb; sv[22] = -dgd; sv[23] = -gb; sv[24] = -dgd; sv[25] = 0; sv[26] = 0;
    // gdq: Dd += gdq, Ds -= gdq, DPd -= gdq, DPs += gdq
    sv[0] += gdq; sv[26] -= gdq; sv[12] -= gdq; sv[25] += gdq;
    for (let k = 0; k < 27; k++) {
      const r0 = n[STAMPS[k][0]], c0 = n[STAMPS[k][1]];
      if (r0 > 0 && c0 > 0) at(c, r0 - 1, c0 - 1, sv[k]);
    }
    for (let k = 0; k < 7; k++) if (n[k] > 0) c.z[n[k] - 1] += rhs[k];
  }
  /** ngspice VDMOSconvTest (its MOS term uses -gm delvgs in both modes) */
  converged(c: Ctx) {
    const [vgs, vds, vd] = this.volts(c);
    const vgd = vgs - vds, vgdo = this.vgs - this.vds, delvgs = vgs - this.vgs, delvds = vds - this.vds, delvgd = vgd - vgdo;
    const cdhat = this.mode >= 0 ? this.cd - this.gm * delvgs + this.gds * delvds : this.cd - this.gm * delvgd + this.gds * delvds;
    const rt = CONV.reltol, at = CONV.abstol;
    if (Math.abs(cdhat - this.cd) >= rt * Math.max(Math.abs(cdhat), Math.abs(this.cd)) + at) return false;
    const cdh = this.dcd + this.dgd * (vd - this.vd);
    return Math.abs(cdh - this.dcd) <= rt * Math.max(Math.abs(cdh), Math.abs(this.dcd)) + at;
  }
  accept(c: Ctx) {
    // vdmos.rs pin_currents: the current into each terminal from the last load's linearisation
    const n = this.nodes7(), it = [0, 0, 0, 0, 0, 0, 0], sv = this.sv;
    for (let k = 0; k < 27; k++) it[STAMPS[k][0]] += sv[k] * nv(c, n[STAMPS[k][1]]);
    for (let k = 0; k < 7; k++) it[k] -= this.rhs[k];
    const [d, g, s, dp, gp, sp, rp] = n;
    this.pinI[0] = it[TD] + (dp === d ? it[TDP] : 0);
    this.pinI[1] = it[TG] + (gp === g ? it[TGP] : 0);
    this.pinI[2] = it[TS] + (sp === s ? it[TSP] : 0) + (rp === s ? it[TRP] : 0);
    if (this.pinI.length >= 4) this.pinI[3] = 0;
    this.vgs1 = this.vgs; this.vds1 = this.vds; this.cap1[0] = this.cap[0]; this.cap1[1] = this.cap[1];
    for (const q of this.qs) q.accept();
  }
  lte(c: Ctx, o: LteRec) { for (const q of this.qs) recState(c, o, c.dc ? q.q1 : q.q0, q.c0); }
  save() { return { v: [this.vgs, this.vds, this.vd, this.von, this.vgs1, this.vds1, this.cap1[0], this.cap1[1]], q: this.qs.map(q => [q.q1, q.c1, q.q2]) }; }
  restore(s: any) {
    if (!s || !Array.isArray(s.v)) return;
    [this.vgs, this.vds, this.vd, this.von, this.vgs1, this.vds1] = s.v;
    this.cap1 = s.v.slice(6, 8);
    if (Array.isArray(s.q)) s.q.forEach((x: number[], k: number) => { if (this.qs[k]) [this.qs[k].q1, this.qs[k].c1, this.qs[k].q2] = x; });
    this.started = true;
  }
  nlDesc(c: Ctx) { return `drain ${nv(c, this.n[0]).toFixed(3)} V, gate ${nv(c, this.n[1]).toFixed(3)} V, source ${nv(c, this.n[2]).toFixed(3)} V`; }
}
// devices.ts builds a MOSFET of variant vdmos (or vdmos = 1) with this class
MOS_ALT.vdmos = Vdmos as unknown as DevCtor;
export const DEVICES: Record<string, DevCtor> = {};
export const DISCRETE: string[] = [];
export function dcGroups(_part: BscPart): number[][] | null { return null; }
