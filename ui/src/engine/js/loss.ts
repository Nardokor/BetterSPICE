// The loss model of MOSFET, IGBT and diode (`loss_model` = 1): crates/bs-engine/src/devices/loss.rs, line for line. An
// ideal switch with the datasheet's drop, whose switching energies are added per event, scaled with the switched current
// and voltage. The figures and their defaults are engine/lossModel.ts; the model, its formulas and their source are
// written down in loss.rs.
import { Dev, LOSS_ALT, nv, stG, stGm, stI, type Ctx, type ParamSpec } from './devices';
import { GOFF, SLOPE, lossFigures, lossThresholds, type LossFigures } from '../lossModel';
import { eng, engineValue } from '../format';
import type { BscPart } from '../types';

const KNEE_W = 5e-3, COND_MIN = 1e-6, CHATTER = 60, EVENT_TOL = 1e-9;

interface Knee { v0: number; g: number }
/** through (v, i) with the slope r: i = (w / r) ln(1 + exp((v - v0) / w)) */
function kneeThrough(v: number, i: number, r0: number): Knee {
  const r = Math.max(r0, 1e-6 / i), y = (r * i) / KNEE_W;
  return { v0: v - KNEE_W * (y > 40 ? y : Math.log(Math.exp(y) - 1)), g: 1 / r };
}
/** [current, conductance] of a knee at v */
function kneeI(k: Knee, v: number): [number, number] {
  const u = (v - k.v0) / KNEE_W;
  if (u > 40) return [k.g * KNEE_W * u, k.g];
  if (u < -700) return [0, 0];
  const e = Math.exp(u);
  return [k.g * KNEE_W * Math.log1p(e), (k.g * e) / (1 + e)];
}

type Ev = 'on' | 'off' | 'rr';
interface Pending { ev: Ev; known: number; at: number; n: number }
interface Sample { t: number; v: number; i: number }
interface Run {
  fresh: boolean; dc: boolean; on: boolean; cond: boolean; flipped: boolean; last: Sample; p: number;
  hist: [number, number][]; wait: Pending[]; eCond: number; eSw: number; eLast: [number, number, number];
  start: [number, number, number]; mark: [number, number, number] | null; period: [number, number, number] | null; gateMarks: boolean;
  tj: number; tFlip: number; chatter: number;
}
const newRun = (ta: number): Run => ({
  fresh: true, dc: false, on: false, cond: false, flipped: false, last: { t: 0, v: 0, i: 0 }, p: 0, hist: [], wait: [], eCond: 0, eSw: 0, eLast: [0, 0, 0],
  start: [0, 0, 0], mark: null, period: null, gateMarks: false, tj: ta, tFlip: -Infinity, chatter: 0,
});

export class LossSwitch extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  stateTag = 'loss';
  private fig!: LossFigures;
  private pol = 1;
  private gate: [number, number] | null = null;
  private fwd: Knee | null = null;
  private rev: Knee | null = null;
  private bv: Knee | null = null;
  private heat: [number, number, number] | null = null;
  private d = 0; private g = 0; private s = 0; private bulk = -1;
  private run: Run = newRun(27);
  private notes: { code: string; message: string; fix: string; severity: 'warning'; time: number }[] = [];

  setup() {
    const part = this.part, t = part.type, f = this.fig = lossFigures(part);
    const num = (k: string, d: number) => { const v = part.p?.[k]; const x = typeof v === 'number' ? v : typeof v === 'boolean' ? +v : typeof v === 'string' && v.trim() ? engineValue(v, t, k) : NaN; return isFinite(x) ? x : d; };
    if (t === 'diode') { this.d = this.n[1]; this.g = 0; this.s = this.n[0]; } else { this.d = this.n[0]; this.g = this.n[1]; this.s = this.n[2]; }
    this.bulk = (t === 'nmos' || t === 'pmos') && this.n.length > 3 ? this.n[3] : -1;
    this.pol = t === 'pmos' ? -1 : 1;
    this.gate = t === 'diode' ? null : lossThresholds(part);
    const own = (SLOPE * f.vf) / f.itest, bv = Math.abs(num('bv', 0));
    this.fwd = t === 'igbt' ? kneeThrough(f.vce, f.itest, f.rd) : null;
    this.rev = t === 'diode' ? kneeThrough(f.vf, f.itest, f.rd) : t === 'igbt' && num('fwd', 0) === 0 ? null : kneeThrough(f.vf, f.itest, own);
    this.bv = bv > 0 && bv < 1e30 ? { v0: bv, g: 1 / (f.ron > 0 ? f.ron : (SLOPE * Math.max(bv, 1)) / f.itest) } : null;
    const ja = num('rth_ja', 0), rth = ja > 0 ? ja : Math.max(num('rth_jc', 0), 0) + Math.max(num('rth_ca', 0), 0);
    this.heat = rth > 0 ? [rth, Math.max(num('cth', 0), 0), num('tamb', num('temp', 27))] : null;
    if (this.run.fresh && this.heat) this.run.tj = this.heat[2];
    const drop = t === 'igbt' ? f.vce : f.vf;
    this.loadDiags = (t === 'igbt' || t === 'diode') && f.rd * f.itest > drop * (1 + 1e-9)
      ? [{ code: 'E_PARAM', message: `${this.id}: the slope resistance drops more than ${eng(drop, 'V')} at the test current.`, fix: `Set lm_rd of ${this.id} below ${eng(drop / f.itest, 'Ω')}.` }] : [];
  }

  private v(c: Ctx): [number, number] { return [this.pol * (nv(c, this.d) - nv(c, this.s)), this.pol * (nv(c, this.g) - nv(c, this.s))]; }
  private channel(v: number): [number, number] { return this.fwd ? kneeI(this.fwd, v) : [v / this.fig.ron, 1 / this.fig.ron]; }
  private diode(v: number): number { return this.rev ? kneeI(this.rev, -v)[0] : 0; }
  /** drain current and conductance with the channel at share m */
  private drain(v: number, m: number): [number, number] {
    let i = GOFF * v, g = GOFF;
    if (m > 0) { const [ic, gc] = this.channel(v); i += m * ic; g += m * gc; }
    if (this.rev) { const [id, gd] = kneeI(this.rev, -v); i -= id; g += gd; }
    if (this.bv) { const [ib, gb] = kneeI(this.bv, v); i += ib; g += gb; }
    return [i, g];
  }
  /** the channel's share in an operating point, and its slope against the gate voltage */
  private share(vgs: number): [number, number] {
    if (!this.gate) return [0, 0];
    const [von, voff] = this.gate, u = Math.min(Math.max((vgs - voff) / (von - voff), 0), 1), lnOff = Math.log(GOFF * Math.max(this.fig.ron, 1e-6));
    // from 0 to 1 exactly: the open switch's leak is drain's own (loss.rs)
    const e = Math.exp((1 - u * u * (3 - 2 * u)) * lnOff), off = Math.exp(lnOff);
    return [(e - off) / (1 - off), ((-e / (1 - off)) * lnOff * 6 * u * (1 - u)) / (von - voff)];
  }
  private flips(vgs: number): boolean { return !!this.gate && (this.run.on ? vgs < this.gate[1] : vgs > this.gate[0]); }

  stampNL(c: Ctx) {
    const [v, vgs] = this.v(c);
    const [m, dm] = c.dc || this.run.fresh ? this.share(vgs) : [this.run.on ? 1 : 0, 0];
    const [i, g] = this.drain(v, m);
    stG(c, this.d, this.s, g);
    let ieq = i - g * v;
    if (dm !== 0) { const gm = dm * this.channel(v)[0]; stGm(c, this.d, this.s, this.g, this.s, gm); ieq -= gm * vgs; }
    stI(c, this.d, this.s, this.pol * ieq);
    if (this.gate) stG(c, this.g, this.s, GOFF);
    if (this.bulk >= 0) stG(c, this.bulk, this.s, GOFF);
  }

  event(c: Ctx): boolean { return !c.dc && !this.run.fresh && this.flips(this.v(c)[1]); }

  private window(e: number): number { return (2 * e) / (this.fig.vtest * this.fig.itest); }
  private book(ev: Ev, v: number, i: number) {
    const f = this.fig, k = ev === 'on' ? 0 : ev === 'off' ? 1 : 2, e = [f.eon, f.eoff, f.err][k] * (Math.max(v, 0) / f.vtest) * (Math.max(i, 0) / f.itest);
    this.run.eLast[k] = e;
    this.run.eSw += e;
    if (this.heat && this.heat[1] > 0) this.run.tj += e / this.heat[1];
  }
  private settle(now: Sample, cut: boolean) {
    const last = this.run.last;
    this.run.wait = this.run.wait.filter(w => {
      if (!cut && now.t < w.at) { w.n++; return true; }
      const f = cut || w.n === 0 || now.t <= last.t ? 1 : Math.min(Math.max((w.at - last.t) / (now.t - last.t), 0), 1);
      const v = last.v + f * (now.v - last.v), i = last.i + f * (now.i - last.i);
      if (w.ev === 'on') this.book('on', w.known, i); else this.book(w.ev, v, w.known);
      return false;
    });
  }
  private peak(a: number, b: number): number {
    const h = this.run.hist;
    let m = 0;
    for (let k = 0; k < h.length; k++) {
      const [t, i] = h[k];
      if (t >= a && t <= b) m = Math.max(m, i);
      if (k > 0 && h[k - 1][0] < a && t > a) { const [t0, i0] = h[k - 1]; m = Math.max(m, i0 + ((i - i0) * (a - t0)) / (t - t0)); }
    }
    return m;
  }
  private markPeriod(t: number) {
    const r = this.run, m = r.mark;
    if (m && t > m[0]) r.period = [t - m[0], (r.eCond - m[1]) / (t - m[0]), (r.eSw - m[2]) / (t - m[0])];
    r.mark = [t, r.eCond, r.eSw];
  }
  /** [conduction W, switching W]: the last full switching period, else since it, else since the start */
  private average(): [number, number] {
    const r = this.run, t = r.last.t;
    let s = r.start;
    if (r.period && r.mark) { if (t - r.mark[0] <= r.period[0] * (1 + 1e-9)) return [r.period[1], r.period[2]]; s = r.mark; }
    return t > s[0] ? [(r.eCond - s[1]) / (t - s[0]), (r.eSw - s[2]) / (t - s[0])] : [r.p, 0];
  }

  accept(c: Ctx) {
    const [v, vgs] = this.v(c), imin = COND_MIN * this.fig.itest;
    if (c.dc || c.uic || this.run.fresh) {
      const settled = !!c.dc && !c.uic, r = this.run = newRun(this.heat ? this.heat[2] : 27);
      const [i] = this.drain(v, this.share(vgs)[0]), id = this.diode(v);
      r.dc = settled; r.fresh = false; r.start[0] = c.t; r.last = { t: c.t, v, i }; r.p = v * i; r.cond = id > imin; r.hist.push([c.t, id]);
      if (this.heat && settled) r.tj = this.heat[2] + this.heat[0] * Math.max(r.p, 0);
      r.on = !!this.gate && vgs > 0.5 * (this.gate[0] + this.gate[1]);
      this.pins(c, i);
      return;
    }
    const r = this.run, tPrev = r.last.t, h = c.t - tPrev;
    r.dc = false;
    const [i] = this.drain(v, r.on ? 1 : 0), id = this.diode(v), now: Sample = { t: c.t, v, i }, p = v * i;
    this.pins(c, i);
    const de = 0.5 * ((r.flipped ? p : r.p) + p) * h;
    r.eCond += de;
    if (this.heat && this.heat[1] > 0 && h > 0) { const [rth, cth, ta] = this.heat, ss = ta + (rth * de) / h; r.tj = ss + (r.tj - ss) * Math.exp(-h / (rth * cth)); }
    this.settle(now, false);
    let changed = false;
    if (this.rev) {
      const tw = this.window(this.fig.err);
      r.hist.push([c.t, id]);
      if (r.cond && v > 0) {
        r.cond = false; changed = true;
        const v0 = r.last.v, t0 = v0 < 0 ? tPrev + (h * -v0) / (v - v0) : tPrev;
        if (tw > 0) {
          const known = this.peak(t0 - tw, t0);
          if (c.t >= t0 + tw) this.book('rr', v, known); else r.wait.push({ ev: 'rr', known, at: t0 + tw, n: 1 });
        }
      } else if (!r.cond && id > imin) {
        r.cond = true; changed = true;
        if (!r.gateMarks) this.markPeriod(c.t);
      }
      while (r.hist.length > 2 && r.hist[1][0] <= c.t - 1.01 * tw) r.hist.shift();
    }
    const flip = this.flips(vgs);
    if (flip) {
      this.settle(now, true);
      r.on = !r.on;
      if (r.on) {
        if (!r.gateMarks) { r.gateMarks = true; r.mark = null; r.period = null; }
        this.markPeriod(c.t);
      }
      const tw = this.window(r.on ? this.fig.eon : this.fig.eoff);
      if (tw > 0) r.wait.push({ ev: r.on ? 'on' : 'off', known: r.on ? v : i, at: c.t + tw, n: 0 }); else r.eLast[r.on ? 0 : 1] = 0;
      r.chatter = c.t - r.tFlip < 4 * EVENT_TOL ? r.chatter + 1 : 0;
      r.tFlip = c.t;
      if (r.chatter === CHATTER) this.notes.push({ code: 'W_LOSS_GATE', message: `${this.id} switches on and off without end: its source follows its gate.`, fix: `Drive the gate of ${this.id} from its source, or turn its loss model off.`, severity: 'warning', time: c.t });
    }
    r.flipped = flip; r.last = now; r.p = p;
    if (this.heat && this.heat[1] <= 0) { const [a, b] = this.average(); r.tj = this.heat[2] + this.heat[0] * (a + b); }
    if (changed || flip) this.changed = true;
  }
  private pins(c: Ctx, i0: number) {
    const i = this.pol * i0;
    if (!this.gate) { this.pinI[0] = -i; this.pinI[1] = i; return; }
    const ig = GOFF * (nv(c, this.g) - nv(c, this.s)), ib = this.bulk >= 0 ? GOFF * (nv(c, this.bulk) - nv(c, this.s)) : 0;
    this.pinI[0] = i; this.pinI[1] = ig; this.pinI[2] = -i - ig - ib;
    if (this.bulk >= 0) this.pinI[3] = ib;
  }

  takeDiags() { return this.notes.splice(0); }
  extra(): Record<string, number> {
    const r = this.run, [a, b] = this.average();
    return {
      p_loss: a + b, p_cond: a, p_sw: b, ...(this.gate ? { e_on: r.eLast[0], e_off: r.eLast[1] } : {}), ...(this.rev ? { e_rr: r.eLast[2] } : {}),
      e_cond: r.eCond, e_sw: r.eSw, ...(this.heat ? { tj: r.tj } : {}),
    };
  }
  save() { return structuredClone(this.run); }
  restore(s: Run | null) { if (s && typeof s === 'object' && 'eCond' in s) this.run = structuredClone(s); }
  // a turned-down step changed nothing here: only accept() moves the state
  snap() { return undefined; }
  unsnap() {}
}
LOSS_ALT.dev = LossSwitch as unknown as new (part: BscPart, n: number[]) => Dev;
