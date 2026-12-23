// buckic: the buck converter IC, crates/bs-engine/src/devices/ext/power.rs BuckIc line for line (variants async and
// module: VIN SW GND FB EN BST, sync: the same and PG). Averaged current mode: the SW pin sources the inductor current
// I = clamp(kp (vref - V(FB)) + C, -ilim_neg, ilim) while V(SW) stays below dmax V(IN) (the headroom a 10 S source), the
// input draws I V(SW) / V(IN) plus the I^2 R loss (sync: ron_hs and ron_ls weighted by the duty), C the state of an internal integrator node (tau dC/dt = vref - V(FB),
// tau 0.5 ms, 0.05 ms in the switching form) with its anti-windup between -0.1 and 1.1 ilim. With ripple = 1 the transient
// switches at fsw instead: a clock tick turns the high side (ron_hs, VIN to SW) on, the peak current kp e + C or dmax
// turns it off, sync adds the low side (ron_ls) after the dead time and the body diodes; the operating point is the
// averaged steady state. Soft start ramps vref over ss_time after EN rises above ven_on (an EN at the operating point
// starts with the soft start done), EN has 1 MOhm to VIN, BST 1 MOhm to SW, PG is open drain (50 ohm) until
// V(FB) > 0.92 vref, the supply draws iq tanh(V / 0.2). The SW and integrator voltages are step limited (common.rs FdLim).
import type { BscPart } from '../../types';
import { Dev, Edge, nv, stG, stI, at, row, ag0, qhist, recState, fdStamp, JFdLim, fdSettled, smin2, smax2, type Ctx, type LteRec, type ParamSpec } from '../devices';
import type { DevCtor } from './index';
import { num, pos } from '../j1/common';

const VARIANTS = ['async', 'sync', 'module'];
interface BuckP { ron: number; ronOff: number; dmax: number; kp: number; ilim: number; ineg: number; lsDiode: boolean }
const clamp01 = (x: number) => (x > 1 ? 1 : x < 0 ? 0 : x);

/** power.rs buck_core: (switch current, duty) at the block voltages [VIN, SW, GND, C, FB] */
function buckCore(p: BuckP, en: number, vr: number, v: ArrayLike<number>): [number, number] {
  const vin = v[0] - v[2], vsw = v[1] - v[2], c = v[3], vfb = v[4] - v[2];
  const e = vr - vfb, w = 1e-4 * p.ilim;
  const ic = smin2(p.kp * e + c, p.ilim, w);
  const head = 10 * (p.dmax * vin - vsw);
  const i = en * smax2(smin2(ic, head, w), -p.ineg, w);
  return [i, clamp01(vsw / Math.max(vin, 0.1))];
}
/** power.rs buck_i: the averaged block's currents into [VIN, SW, GND, C, FB] */
function buckI(p: BuckP, en: number, vr: number, v: ArrayLike<number>, i: { [k: number]: number }) {
  const [isrc, duty] = buckCore(p, en, vr, v), ron = p.ronOff + duty * (p.ron - p.ronOff);
  const vin = Math.max(v[0] - v[2], 0.1), vsw = v[1] - v[2], vinRaw = v[0] - v[2];
  const ibd = pos(vsw - vinRaw - 0.5, 0.05) / 0.1;
  const ibl = p.lsDiode ? pos(-vsw - 0.5, 0.05) / 0.1 : 0;
  i[1] = -isrc + 1e-6 * vsw + ibd - ibl;
  i[0] = isrc * Math.max(vsw, 0) / vin + isrc * isrc * ron / vin - ibd;
  i[2] = -(i[0] + i[1]);
  const c = v[3], w = 1e-3 * p.ilim;
  i[3] = 10 * (pos(c - 1.1 * p.ilim, w) - pos(-0.1 * p.ilim - p.ineg - c, w));
  i[4] = 0;
}
/** power.rs buck_sw_i: the switching form's currents (high side sh / ron_hs, low side sl / ron_ls, the body diodes) */
function buckSwI(p: BuckP, ronLs: number, sync: boolean, sh: number, sl: number, v: ArrayLike<number>, i: { [k: number]: number }) {
  const vin = v[0] - v[2], vsw = v[1] - v[2];
  const ih = sh / p.ron * (vin - vsw), il = sl / ronLs * vsw;
  const ibd = pos(vsw - vin - 0.5, 0.05) / 0.1;
  const ibl = sync ? pos(-vsw - 0.5, 0.05) / 0.1 : 0;
  i[0] = ih - ibd;
  i[1] = -ih + il + 1e-6 * vsw + ibd - ibl;
  i[2] = -(i[0] + i[1]);
  const c = v[3], w = 1e-3 * p.ilim;
  i[3] = 10 * (pos(c - 1.1 * p.ilim, w) - pos(-0.1 * p.ilim - c, w));
  i[4] = 0;
}

class BuckIc extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; perStep = true; rust = true;
  ok = true; built = false;
  pv: BuckP = { ron: 0.1, ronOff: 0.1, dmax: 0.95, kp: 2, ilim: 3, ineg: 0, lsDiode: false };
  fd = new JFdLim([[1, 2], [3, 2]], 1); fdV: number[] = [0, 0, 0, 0, 0]; fdFresh = false;
  vref = 0.8; ss = 1e-3; venOn = 1.2; iq = 0.5e-3; hasPg = false; hasBst = false;
  enOn = false; tEn = 0; enE = new Edge(0, 1e-6); tAcc = 0;
  ripple = false; sync = false; tPer = 2e-6; ronLs = 0.08; dt = 2e-8;
  hs = new Edge(0, 5e-9); ls = new Edge(0, 5e-9); tTick = 0; tNext = 0; hsOn = false; tran = false;
  /** the integrator's charge tau C: the last two accepted values and the derivative at the last */
  q1 = 0; q2 = 0; c1 = 0;
  setup() {
    const p = this.part, v = p.variant ?? 'async';
    this.ok = VARIANTS.includes(v) && this.n.length >= 6;
    if (!this.ok) {
      this.loadDiags = [{ code: 'E_MODEL', message: `The JS live engine has no model for buckic variant ${v} with ${this.n.length} pins (${this.id}), so it is left open.`, fix: 'Use the WASM engine or Simulate for this part type.', severity: 'warning' }];
      this.open = true; this.nInternal = 0; return;
    }
    this.nInternal = 1;
    // a value set on a built part rebuilds it with its state (live.rs set_param: a part without update rebuilds, save /
    // restore keep the converter from soft-starting again)
    const prev = this.built ? this.save() : null;
    this.pv = { ron: num(p, 'ron_hs', 0.1), ronOff: v === 'sync' ? num(p, 'ron_ls', 0.08) : num(p, 'ron_hs', 0.1), dmax: num(p, 'dmax', 0.95), kp: num(p, 'kp', 2), ilim: num(p, 'ilim', 3), ineg: num(p, 'ilim_neg', 0), lsDiode: v !== 'async' };
    this.fd = new JFdLim([[1, 2], [3, 2]], 1); this.fdFresh = false;
    this.hasPg = this.n.length > 6;
    this.hasBst = this.n[5] !== this.n[1];
    this.vref = num(p, 'vref', 0.8); this.ss = num(p, 'ss_time', 1e-3); this.venOn = num(p, 'ven_on', 1.2); this.iq = num(p, 'iq', 0.5e-3);
    this.enOn = false; this.tEn = 0; this.enE = new Edge(0, 1e-6); this.tAcc = 0;
    this.ripple = num(p, 'ripple', 0) > 0.5; this.sync = v === 'sync';
    this.tPer = 1 / num(p, 'fsw', 5e5); this.ronLs = num(p, 'ron_ls', 0.08); this.dt = num(p, 'deadtime', 2e-8);
    this.hs = new Edge(0, 5e-9); this.ls = new Edge(0, 5e-9); this.tTick = 0; this.tNext = 0; this.hsOn = false; this.tran = false;
    if (prev) this.restore(prev);
    this.built = true;
  }
  get dnode() { return this.internal[0] ?? 0; }
  nodes() { const n = this.n; return [n[0], n[1], n[2], this.dnode, n[3]]; }
  tau() { return this.ripple ? 5e-5 : 5e-4; }
  vrefAt(t: number) { return !this.enOn ? 0 : this.ss <= 0 ? this.vref : this.vref * clamp01((t - this.tEn) / this.ss); }
  /** the peak current command kp e + C */
  ipk(c: Ctx, t: number) {
    const n = this.n, e = this.vrefAt(t) - (nv(c, n[3]) - nv(c, n[2])), x = this.pv.kp * e + nv(c, this.dnode);
    return x > this.pv.ilim ? this.pv.ilim : x < 0 ? 0 : x;
  }
  peakReached(c: Ctx, t: number) {
    const n = this.n, ih = this.hs.value(t) / this.pv.ron * (nv(c, n[0]) - nv(c, n[1]));
    return t >= this.tTick + 1e-7 && ih > this.ipk(c, t);
  }
  /** the clock, peak-current and max-duty transitions of the switching form */
  switching(c: Ctx, t: number): boolean {
    const eps = 1e-15 + 1e-12 * Math.abs(t);
    if (!this.enOn) {
      const ch = this.hsOn || this.ls.target > 0.5;
      this.hsOn = false; this.hs.go(t, 0); this.ls.go(t, 0);
      return ch;
    }
    let ch = false;
    if (t >= this.tNext - eps) {
      this.tTick = Math.max(this.tNext, t - this.tPer);
      this.tNext = this.tTick + this.tPer;
      if (this.ipk(c, t) > 1e-3 * this.pv.ilim) {
        this.hsOn = true;
        this.ls.go(t, 0);
        this.hs.goDelayed(t, this.sync ? this.dt : 0, 1);
      }
      ch = true;
    } else if (this.hsOn && (t >= this.tTick + this.pv.dmax * this.tPer - eps || this.peakReached(c, t))) {
      this.hsOn = false;
      this.hs.go(t, 0);
      if (this.sync) this.ls.goDelayed(t, this.dt, 1);
      ch = true;
    }
    return ch;
  }
  stampA(c: Ctx) {
    if (!this.ok) return;
    const n = this.n, d = this.dnode;
    if (this.hasBst) stG(c, n[5], n[1], 1e-6);
    stG(c, n[4], n[0], 1e-6);
    // duty integrator: tau dC/dt = vref - V(FB) (k = 1), a 1 nS leak, discharged while disabled
    const r = row(d);
    at(c, r, r, 1e-9 + ag0(c) * this.tau() + (this.enOn ? 0 : 1));
    at(c, r, row(n[3]), 1); at(c, r, row(n[2]), -1);
  }
  stampZ(c: Ctx) {
    if (!this.ok) return;
    const r = row(this.dnode);
    c.z[r] += this.vrefAt(c.t) - qhist(c, this.q1, this.q2, this.c1);
  }
  fdPoint(c: Ctx) {
    const nd = this.nodes(), v = this.fdV;
    for (let k = 0; k < 5; k++) v[k] = nv(c, nd[k]);
    this.fd.apply(v);
    return this.fd.limited;
  }
  limitLoad(c: Ctx, _pred: boolean) {
    if (!this.ok) return false;
    const lim = this.fdPoint(c);
    this.fdFresh = true;
    return lim;
  }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    // the iterations without a limiting pass first (the DC solve's first) limit here
    if (!this.fdFresh) this.fdPoint(c);
    this.fdFresh = false;
    const p = this.pv, t = c.t;
    if (this.ripple && !c.dc) {
      const sh = this.hs.value(t), sl = this.ls.value(t), rl = this.ronLs, sy = this.sync;
      fdStamp(c, this.nodes(), this.fdV, (v, i) => buckSwI(p, rl, sy, sh, sl, v, i));
    } else {
      const en = this.enE.value(t), vr = this.vrefAt(t);
      fdStamp(c, this.nodes(), this.fdV, (v, i) => buckI(p, en, vr, v, i));
    }
    const n = this.n;
    if (this.hasPg) {
      const good = nv(c, n[3]) - nv(c, n[2]) > 0.92 * this.vref && this.enOn;
      stG(c, n[6], n[2], good ? 1e-9 : 1 / 50);
    }
    const v = nv(c, n[0]) - nv(c, n[2]), th = Math.tanh(v / 0.2), gq = this.iq * (1 - th * th) / 0.2;
    stG(c, n[0], n[2], gq); stI(c, n[0], n[2], this.iq * th - gq * v);
  }
  /** power.rs BuckIc::converged: the operating point ends on settled currents, to 50 nA */
  converged(c: Ctx) {
    if (!this.ok || !c.dc) return true;
    const p = this.pv, en = this.enE.value(c.t), vr = this.vrefAt(c.t);
    return fdSettled(this.nodes().map(k => nv(c, k)), this.fdV, 5e-8, (v, i) => buckI(p, en, vr, v, i));
  }
  event(c: Ctx) {
    if (!this.ok || c.dc) return false;
    return (nv(c, this.n[4]) - nv(c, this.n[2]) > this.venOn) !== this.enOn || (this.ripple && this.hsOn && this.peakReached(c, c.t));
  }
  accept(c: Ctx) {
    if (!this.ok) return;
    const t = c.t;
    this.tAcc = t;
    this.tran = !c.dc;
    // the integrator's history (LoadCtx::integrate's state at the accepted point)
    const f = this.tau() * nv(c, this.dnode);
    if (c.dc) { this.q1 = f; this.q2 = f; this.c1 = 0; }
    else { this.c1 = ag0(c) * f + qhist(c, this.q1, this.q2, this.c1); this.q2 = this.q1; this.q1 = f; }
    const en = nv(c, this.n[4]) - nv(c, this.n[2]) > this.venOn;
    let ch = false;
    if (this.ripple && !c.dc && en === this.enOn) ch = this.switching(c, t);
    else {
      // the operating point is the averaged steady state: switching starts at t = 0
      if (this.ripple && c.dc) this.tNext = t;
      if (en !== this.enOn) {
        this.enOn = en;
        // enabled at the operating point: soft start already over
        this.tEn = c.dc ? t - this.ss : t;
        const v = en ? 1 : 0;
        if (c.dc) this.enE = new Edge(v, 1e-6); else this.enE.go(t, v);
        ch = true;
      }
    }
    if (ch) this.changed = true;
    this.pins(c);
  }
  lte(c: Ctx, o: LteRec) {
    if (!this.ok) return;
    const f = this.tau() * nv(c, this.dnode);
    recState(c, o, c.dc ? this.q1 : f, ag0(c) * f + qhist(c, this.q1, this.q2, this.c1));
  }
  pins(c: Ctx) {
    const n = this.n, out = n.map(() => 0), v = this.nodes().map(k => nv(c, k)), i = [0, 0, 0, 0, 0], t = this.tAcc;
    if (this.ripple && this.tran) buckSwI(this.pv, this.ronLs, this.sync, this.hs.value(t), this.ls.value(t), v, i);
    else buckI(this.pv, this.enE.value(t), this.vrefAt(t), v, i);
    out[0] += i[0]; out[1] += i[1]; out[2] += i[2];
    const iq = this.iq * Math.tanh((nv(c, n[0]) - nv(c, n[2])) / 0.2);
    out[0] += iq; out[2] -= iq;
    if (this.hasBst) { const ib = (nv(c, n[5]) - nv(c, n[1])) * 1e-6; out[5] += ib; out[1] -= ib; }
    const ie = (nv(c, n[4]) - nv(c, n[0])) * 1e-6;
    out[4] += ie; out[0] -= ie;
    if (this.hasPg) {
      const good = nv(c, n[3]) - nv(c, n[2]) > 0.92 * this.vref && this.enOn;
      const ip = (nv(c, n[6]) - nv(c, n[2])) * (good ? 1e-9 : 1 / 50);
      out[6] += ip; out[2] -= ip;
    }
    this.pinI = out;
    this.duty = buckCore(this.pv, 1, this.vrefAt(t), v)[1];
  }
  duty = 0;
  nextBreakpoint(t: number) {
    if (!this.ok) return Infinity;
    const s = this.tEn + this.ss;
    let b = this.enOn && s > t ? s : Infinity;
    b = Math.min(b, this.enE.nextBreakpoint(t));
    if (this.ripple) {
      b = Math.min(b, this.hs.nextBreakpoint(t), this.ls.nextBreakpoint(t));
      if (this.enOn) for (const x of [this.tNext, this.tTick + this.pv.dmax * this.tPer, this.tTick + 1e-7]) if (x > t + 1e-15) b = Math.min(b, x);
    }
    return b;
  }
  /** power.rs save: a topology edit must not soft-start the converter again */
  save() {
    if (!this.ok) return null;
    const e = (x: Edge) => [x.from, x.target, x.t0];
    return [this.enOn ? 1 : 0, this.tEn, this.tTick, this.tNext, this.hsOn ? 1 : 0, this.tran ? 1 : 0, ...e(this.enE), ...e(this.hs), ...e(this.ls)];
  }
  restore(s: any) {
    if (!this.ok || !Array.isArray(s) || s.length < 15) return;
    this.enOn = s[0] !== 0; this.tEn = s[1]; this.tTick = s[2]; this.tNext = s[3]; this.hsOn = s[4] !== 0; this.tran = s[5] !== 0;
    const r = (x: Edge, k: number) => { const y = new Edge(0, x.tr); y.from = s[k]; y.target = s[k + 1]; y.t0 = s[k + 2]; return y; };
    this.enE = r(this.enE, 6); this.hs = r(this.hs, 9); this.ls = r(this.ls, 12);
  }
  extra() { return this.ok ? { duty: this.duty } : null; }
}

export const DEVICES: Record<string, DevCtor> = { buckic: BuckIc };
export const DISCRETE = ['buckic'];
/** power.rs dc_info: every pin but PG in one group (BST has its 1 MOhm to SW) */
export function dcGroups(part: BscPart): number[][] | null {
  if (part.type !== 'buckic') return null;
  const n = Math.min(part.pins.length, part.variant === 'sync' ? 7 : 6);
  return [Array.from({ length: n }, (_, k) => k).filter(k => k !== 6)];
}
