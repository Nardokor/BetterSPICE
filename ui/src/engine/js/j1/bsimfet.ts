// A MOSFET on a BSIM3v3 card (`level` 7, 8 or 49): the device around the equations of ../bsim3.ts, line for line crates/bs-engine/src/devices/semi/bsim3.rs
// `load`: the voltage steps every SPICE MOSFET takes, channel and substrate current, the terminal charges in five pairs, overlap and junctions, the sheet
// resistances as inner drain and source. devices.ts builds a MOSFET with this class through MOS_ALT.
import type { BscPart } from '../../types';
import { Dev, QSt, nv, ag0, at, stG, recState, fetlim, limvds, CONV, MOS_ALT, type Ctx, type LteRec, type ParamSpec } from '../devices';
import { pnjlimL } from '../solver';
import { bsim3Eval, bsim3Junction, bsim3Overlap, bsim3Size, type Bsim3Size, type D } from '../bsim3';
import type { DevCtor } from './index';
import { partNum } from '../../format';

type V3 = [number, number, number];
/** the two terminals of each charge: gate, bulk, drain, source as 0 to 3 */
const PAIR: [number, number][] = [[0, 3], [1, 3], [2, 3], [0, 2], [1, 2]];

class Bsim3 extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  ty = 1; mult = 1; s!: Bsim3Size;
  v: V3 = [0, 0, 0]; von = 0; idc = 0; gd: V3 = [0, 0, 0];
  /** stamped: slopes of the currents into gate, bulk, inner drain, inner source over those four voltages, and their constants */
  g = [0, 1, 2, 3].map(() => [0, 0, 0, 0]); i0 = [0, 0, 0, 0];
  qs = PAIR.map(() => new QSt());
  private started = false;
  setup() {
    const m = new Map<string, number>();
    for (const [k, v] of Object.entries(this.part.p ?? {})) {
      const x = partNum(v, NaN);
      if (Number.isFinite(x) && !m.has(k.toLowerCase())) m.set(k.toLowerCase(), x);
    }
    const t = m.get('temp');
    this.ty = this.part.type === 'pmos' ? -1 : 1;
    this.mult = m.get('mult') ?? 1;
    this.s = bsim3Size((k) => m.get(k), this.ty < 0, (t === undefined ? 300.15 : t + 273.15) + (m.get('dtemp') ?? 0));
    this.nInternal = (this.s.rd > 0 ? 1 : 0) + (this.s.rs > 0 ? 1 : 0);
    if (!this.started) { this.v = [this.s.vth0 + 0.1, 0.1, 0]; this.von = this.s.vth0; this.started = true; }
  }
  /** gate, bulk, inner drain, inner source as nodes of this engine */
  nodes(): [number, number, number, number] {
    const n = this.n;
    let k = 0;
    const d = this.s.rd > 0 ? this.internal[k++] : n[0], s = this.s.rs > 0 ? this.internal[k++] : n[2];
    return [n[1], n.length >= 4 ? n[3] : n[2], d, s];
  }
  volts(c: Ctx): V3 {
    const [g, b, d, s] = this.nodes(), t = this.ty, vs = nv(c, s);
    return [t * (nv(c, g) - vs), t * (nv(c, d) - vs), t * (nv(c, b) - vs)];
  }
  limitLoad(c: Ctx, pred: boolean) {
    let [vgs, vds, vbs] = this.volts(c);
    if (pred) this.v = [vgs, vds, vbs];
    const o = this.v, von = this.von, s = this.s;
    let vgd = vgs - vds;
    if (o[1] >= 0) { vgs = fetlim(vgs, o[0], von); vds = limvds(vgs - vgd, o[1]); } else { vgd = fetlim(vgd, o[0] - o[1], von); vds = -limvds(-(vgs - vgd), -o[1]); vgs = vgd + vds; }
    const vcrit = (is: number) => s.nvtm * Math.log(s.nvtm / (Math.SQRT2 * Math.max(is, 1e-28)));
    let lim: boolean;
    if (vds >= 0) { const r = pnjlimL(vbs, o[2], s.nvtm, vcrit(s.js[0])); vbs = r[0]; lim = r[1]; } else { const r = pnjlimL(vbs - vds, o[2] - o[1], s.nvtm, vcrit(s.js[1])); vbs = r[0] + vds; lim = r[1]; }
    this.v = [vgs, vds, vbs];
    return lim;
  }
  /** bsim3.rs `channel`: drain and substrate current and the charges of gate, bulk, drain, source, in either direction */
  channel([vgs, vds, vbs]: V3): { id: D; isub: D; q: D[]; vth: number } {
    const rest = (a: D, b: D, d: D): D => [-(a[0] + b[0] + d[0]), -(a[1] + b[1] + d[1]), -(a[2] + b[2] + d[2]), -(a[3] + b[3] + d[3])];
    if (vds >= 0) { const o = bsim3Eval(this.s, vgs, vds, vbs); return { id: o.ids, isub: o.isub, q: [o.qg, o.qb, o.qd, rest(o.qg, o.qb, o.qd)], vth: o.vth }; }
    const o = bsim3Eval(this.s, vgs - vds, -vds, vbs - vds), back = (d: D): D => [d[0], d[1], -d[1] - d[2] - d[3], d[3]];
    const i = back(o.ids), qg = back(o.qg), qb = back(o.qb), qs = back(o.qd);
    return { id: [-i[0], -i[1], -i[2], -i[3]], isub: back(o.isub), q: [qg, qb, rest(qg, qb, qs), qs], vth: o.vth };
  }
  stampNL(c: Ctx) {
    const s = this.s, v = this.v, [vgs, vds, vbs] = v, gmin = 1e-12, r = this.channel(v);
    const i = [0, 0, 0, 0], g = [0, 1, 2, 3].map(() => [0, 0, 0]);
    const put = (k: number, x: number, a: number, b: number, e: number) => { i[k] += x; g[k][0] += a; g[k][1] += b; g[k][2] += e; };
    const putD = (k: number, d: D, f: number) => put(k, f * d[0], f * d[1], f * d[2], f * d[3]);
    putD(2, r.id, 1); putD(3, r.id, -1);
    putD(vds >= 0 ? 2 : 3, r.isub, 1); putD(1, r.isub, -1);
    const js = bsim3Junction(s, 0, vbs, gmin), jd = bsim3Junction(s, 1, vbs - vds, gmin), os = bsim3Overlap(s, vgs, s.cgso, s.cgsl), od = bsim3Overlap(s, vgs - vds, s.cgdo, s.cgdl);
    const sum = PAIR.map(() => [0, 0, 0, 0]);
    const add = (k: number, q: number, a: number, b: number, e: number) => { const x = sum[k]; x[0] += q; x[1] += a; x[2] += b; x[3] += e; };
    for (let k = 0; k < 3; k++) add(k, ...r.q[k]);
    add(0, os[0], os[1], 0, 0); add(3, od[0], od[1], -od[1], 0);
    // gate to bulk as gate to source less bulk to source
    add(0, s.cgbo * (vgs - vbs), s.cgbo, 0, -s.cgbo); add(1, -s.cgbo * (vgs - vbs), -s.cgbo, 0, s.cgbo);
    add(1, js[2], 0, 0, js[3]); add(4, jd[2], 0, -jd[3], jd[3]);
    put(1, js[0] + jd[0], 0, -jd[1], js[1] + jd[1]); put(3, -js[0], 0, 0, -js[1]); put(2, -jd[0], 0, jd[1], -jd[1]);
    const a0 = c.dc ? 0 : ag0(c);
    PAIR.forEach(([a, b], k) => {
      const x = sum[k], cq = this.qs[k].integ(c, x[0]);
      put(a, cq, a0 * x[1], a0 * x[2], a0 * x[3]); put(b, -cq, -a0 * x[1], -a0 * x[2], -a0 * x[3]);
    });
    this.von = r.vth; this.idc = r.id[0]; this.gd = [r.id[1], r.id[2], r.id[3]];
    const m = this.mult, n = this.nodes();
    for (let k = 0; k < 4; k++) {
      const [a, b, e] = g[k], row = this.g[k];
      row[0] = m * a; row[1] = m * e; row[2] = m * b; row[3] = -m * (a + b + e);
      this.i0[k] = this.ty * m * (i[k] - a * vgs - b * vds - e * vbs);
      for (let j = 0; j < 4; j++) at(c, n[k] - 1, n[j] - 1, row[j]);
      if (n[k] > 0) c.z[n[k] - 1] -= this.i0[k];
    }
    for (const [x, a, b] of [[s.rd, this.n[0], n[2]], [s.rs, this.n[2], n[3]]]) if (x > 0) stG(c, a, b, m / x);
  }
  converged(c: Ctx) {
    const v = this.volts(c), hat = this.idc + this.gd[0] * (v[0] - this.v[0]) + this.gd[1] * (v[1] - this.v[1]) + this.gd[2] * (v[2] - this.v[2]);
    return Math.abs(hat - this.idc) <= CONV.reltol * Math.max(Math.abs(hat), Math.abs(this.idc)) + CONV.abstol;
  }
  accept(c: Ctx) {
    const n = this.nodes(), [ig, ib, id, is] = this.g.map((r, k) => this.i0[k] + r.reduce((a, y, j) => a + y * nv(c, n[j]), 0));
    for (const q of this.qs) q.accept();
    this.pinI[0] = id; this.pinI[1] = ig;
    if (this.n.length >= 4) { this.pinI[2] = is; this.pinI[3] = ib; } else this.pinI[2] = is + ib;
  }
  lte(c: Ctx, o: LteRec) { for (const q of this.qs) recState(c, o, c.dc ? q.q1 : q.q0, q.c0); }
  save() { return { v: [...this.v, this.von], q: this.qs.map((q) => [q.q1, q.c1, q.q2]) }; }
  restore(s: any) {
    if (!s || !Array.isArray(s.v)) return;
    this.v = [s.v[0], s.v[1], s.v[2]]; this.von = s.v[3];
    if (Array.isArray(s.q)) s.q.forEach((x: number[], k: number) => { if (this.qs[k]) [this.qs[k].q1, this.qs[k].c1, this.qs[k].q2] = x; });
    this.started = true;
  }
  nlDesc(c: Ctx) { return `drain ${nv(c, this.n[0]).toFixed(3)} V, gate ${nv(c, this.n[1]).toFixed(3)} V, source ${nv(c, this.n[2]).toFixed(3)} V`; }
}
MOS_ALT.bsim3 = Bsim3 as unknown as DevCtor;
export const DEVICES: Record<string, DevCtor> = {};
export const DISCRETE: string[] = [];
export function dcGroups(_part: BscPart): number[][] | null { return null; }
