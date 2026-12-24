// pwmctl (vmode, cmode, hyst, cot, pfc_tm, llc, qr) and ledctl (buck_cc, boost_cc): the switching controllers of
// crates/bs-engine/src/devices/ext/ctrl_pwm.rs PwmCtl, with ctrl.rs Out, Pull, supply and common.rs Drive / FdLim, line for
// line. The error amplifier is a transconductance ea_gm into COMP with the output resistance ea_gain / ea_gm, COMP clamped
// to 0.1 .. 5 V (a forward-difference block whose COMP moves at most 1 V per Newton iteration), the reference ramped over
// ss_time after enable (0 at the DC point). The comparators are located as events, the state changes at the accepted
// point, the clock ticks and the timed ends are breakpoints. GATE swings VIN (clamped to vclamp) .. GND behind 10 V /
// gate_drive over a 10 ns edge; the 13-pin form adds HO (BOOT .. SW) and LO with the dead time. UVLO on VIN, EN at 1.2 V
// with a 1 Mohm pull-up.
import type { BscPart } from '../../types';
import { Dev, Edge, nv, stG, stI, at, fdStamp, JFdLim, type Ctx, type ParamSpec } from '../devices';
import type { DevCtor } from './index';
import { num } from './common';
import { DutyMeter } from '../dutyMeter';

const PWM_VARIANTS = ['vmode', 'cmode', 'hyst', 'cot', 'pfc_tm', 'llc', 'qr'];
const LED_VARIANTS = ['buck_cc', 'boost_cc'];
const P_PWM = ['VIN', 'GND', 'FB', 'COMP', 'CS', 'GATE', 'SS', 'EN', 'RT', 'SW', 'BOOT', 'HO', 'LO'];
type Mode = 'vmode' | 'cmode' | 'hyst' | 'cot' | 'pfc' | 'llc' | 'qr' | 'led';
const VIN = 0, GND = 1;

/** common.rs ramp2 (ctrl.rs knee): the C1 soft ramp without a tail below 0 */
const knee = (x: number, w: number): [number, number] => (x <= 0 ? [0, 0] : x < w ? [x * x / (2 * w), x / w] : [x - 0.5 * w, 1]);
/** ctrl.rs hyst: a comparator with hysteresis, the new state from the present one */
const hyst = (v: number, th: number, hys: number, prev: boolean) => (prev ? v > th - 0.5 * hys : v > th + 0.5 * hys);
/** num.rs smin: the smooth minimum with corner width w */
const smin = (a: number, b: number, w: number) => { const d = a - b; return 0.5 * (a + b - Math.sqrt(d * d + w * w)); };
/** ctrl_pwm.rs ea_i: the COMP block (COMP, FB, GND), the current into the part */
function eaI(gm: number, go: number, vref: number, v: ArrayLike<number>, i: { [k: number]: number }) {
  const vc = v[0] - v[2], vfb = v[1] - v[2];
  const [hi] = knee(vc - 5, 1e-3), [lo] = knee(0.1 - vc, 1e-3);
  const ic = -gm * (vref - vfb) + go * vc + 0.05 * (hi - lo);
  i[0] = ic; i[1] = 0; i[2] = -ic;
}

/** ctrl.rs Out: a gate / logic output, a Norton drive (common.rs Drive) between two supply nodes whose weight follows a
 *  smooth edge; pull-up rs, pull-down rk; the high level clamped to vclamp above the low rail */
class Out {
  e: Edge;
  /** its duty and period, for the readouts (ctrl.rs Out.duty) */
  duty = new DutyMeter();
  constructor(public o: number, public h: number, public l: number, public pin: number, public hpin: number, public lpin: number, public rs: number, public rk: number, tr: number, public vclamp: number) { this.e = new Edge(0, tr); }
  gw(c: Ctx, t: number): [number, number] {
    const w = this.e.value(t), g = w / this.rs + (1 - w) / this.rk, span = nv(c, this.h) - nv(c, this.l);
    const wc = Number.isFinite(this.vclamp) && span > this.vclamp ? w * this.vclamp / span : w;
    return [g, Math.min(Math.max(wc, 0), 1)];
  }
  /** Drive::load(g, w, 0): i = g (vo - w vh - (1 - w) vl), rows o +i, h -w i, l -(1 - w) i */
  stamp(c: Ctx) {
    const [g, w] = this.gw(c, c.t), nd = [this.o, this.h, this.l], jrow = [g, -g * w, -g * (1 - w)], wr = [1, -w, -(1 - w)];
    for (let r = 0; r < 3; r++) for (let k = 0; k < 3; k++) if (nd[r] > 0 && nd[k] > 0) at(c, nd[r] - 1, nd[k] - 1, wr[r] * jrow[k]);
  }
  currents(c: Ctx, t: number, out: number[]) {
    const [g, w] = this.gw(c, t), i = g * (nv(c, this.o) - w * nv(c, this.h) - (1 - w) * nv(c, this.l));
    out[this.pin] += i; out[this.hpin] += -w * i; out[this.lpin] += -(1 - w) * i;
  }
  high() { return this.e.target > 0.5; }
  /** to `on` after `delay` (nothing when already heading there) */
  set(t: number, on: boolean, delay: number, dc: boolean): boolean {
    const v = on ? 1 : 0;
    if (dc) { const ch = this.e.target !== v || this.e.from !== v; const e = new Edge(v, this.e.tr); e.tr = this.e.tr; this.e = e; this.duty.reset(on); return ch; }
    if (this.e.target === v) return false;
    this.e.goDelayed(t, delay, v);
    this.duty.watch(this.e, false);
    return true;
  }
}

class PwmCtl extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; perStep = true; rust = true;
  ok = true; mode: Mode = 'vmode';
  fb = -1; comp = -1; cs = -1; rt = -1; en = -1;
  gate!: Out; hs: [Out, Out] | null = null; pulls: [number, number, number][] = [];
  gm = 1e-3; go = 1e-7; fd = new JFdLim([[0, 2]], 1); fdV: number[] = [0, 0, 0]; fdFresh = false;
  vref = 0.8; tPer = 5e-6; dmax = 0.9; dmin = 0; slope = 0; csGain = 3; csLimit = 1; vcs = 0.2; ssTime = 1e-3; uvOn = 4.5; uvOff = 4; dt = 5e-8; dtLo = 5e-8;
  ton = 1e-6; blank = 1e-7; vramp = 2; vhys = 0.01; fmin = 1e5; fmax = 4e5; zcdTh = 0.05; toffMin = 2e-7; tRestart = 50e-6; iq = 2e-3; tonAuto = false; fswV = 0;
  dutyAvg = 0; run = false; uv = false; enOn = false; on = false; tStart = 0; tTick = 0; tNext = Infinity; tOn = -1; tOff = -1; tAcc = 0; cycles = 0;
  built = false;
  setup() {
    const p = this.part, led = p.type === 'ledctl';
    const prev = this.built ? this.save() : null;
    const v = p.variant ?? (led ? 'buck_cc' : 'vmode');
    this.ok = led ? LED_VARIANTS.includes(v) && this.n.length === 5 : PWM_VARIANTS.includes(v) && (this.n.length === 9 || this.n.length === 13);
    if (!this.ok) {
      this.loadDiags = [{ code: 'E_MODEL', message: `The JS live engine has no model for ${p.type} variant ${v} with ${this.n.length} pins (${this.id}), so it is left open.`, fix: 'Use the WASM engine or Simulate for this part type.', severity: 'warning' }];
      this.open = true; return;
    }
    let gate: number, extra: number[], sync: boolean;
    if (led) { this.mode = 'led'; this.fb = -1; this.comp = -1; this.cs = 2; gate = 3; this.rt = -1; this.en = 4; extra = []; sync = false; }
    else {
      this.mode = ({ vmode: 'vmode', cmode: 'cmode', hyst: 'hyst', cot: 'cot', pfc_tm: 'pfc', llc: 'llc' } as Record<string, Mode>)[v] ?? 'qr';
      const i = (s: string) => P_PWM.indexOf(s);
      this.fb = i('FB'); this.comp = i('COMP'); this.cs = i('CS'); gate = i('GATE'); this.rt = i('RT'); this.en = i('EN'); extra = [i('SS')]; sync = this.n.length >= 13;
    }
    const m = this.mode, fsw = num(p, 'fsw', m === 'led' ? 1e5 : 2e5), gd = num(p, 'gate_drive', 1), rs = 10 / gd, vclamp = num(p, 'vclamp', 15), n = this.n;
    const out = (pin: number, h: number, l: number, vc: number) => new Out(n[pin], n[h], n[l], pin, h, l, rs, 0.7 * rs, 10e-9, vc);
    this.gate = out(gate, VIN, GND, vclamp);
    this.hs = sync ? [out(11, 10, 9, Infinity), out(12, VIN, GND, vclamp)] : null;
    this.pulls = [];
    for (const k of [this.fb, this.cs, this.rt, ...extra]) if (k >= 0) this.pulls.push([k, GND, 1 / (k === this.fb ? 1e8 : 1e7)]);
    if (this.en >= 0) this.pulls.push([this.en, VIN, 1 / 1e6]);
    this.gm = num(p, 'ea_gm', 1e-3); this.go = this.gm / num(p, 'ea_gain', 1e4);
    this.fd = new JFdLim([[0, 2]], 1);
    const uvOn = num(p, 'uvlo_on', 4.5);
    this.vref = num(p, 'vref', m === 'pfc' ? 2.5 : 0.8); this.tPer = 1 / fsw;
    this.dmax = num(p, 'dmax', m === 'led' ? 0.95 : 0.9); this.dmin = num(p, 'dmin', 0); this.slope = num(p, 'slope', 0);
    this.csGain = num(p, 'cs_gain', 3); this.csLimit = num(p, 'cs_limit', 1); this.vcs = num(p, 'vcs', 0.2);
    this.ssTime = num(p, 'ss_time', m === 'led' ? 0 : 1e-3); this.uvOn = uvOn; this.uvOff = num(p, 'uvlo_off', Math.max(uvOn - 0.5, 0));
    this.dt = num(p, 'deadtime', 5e-8); this.dtLo = num(p, 'dt_lo', this.dt); this.ton = num(p, 'ton', m === 'pfc' ? 10e-6 : 1e-6); this.blank = num(p, 'blanking', 1e-7);
    this.vramp = num(p, 'vramp', 2); this.vhys = num(p, 'vhys', 0.01); this.fmin = num(p, 'fmin', 0.5 * fsw); this.fmax = num(p, 'fmax', 2 * fsw);
    this.zcdTh = num(p, 'zcd_th', 0.05); this.toffMin = num(p, 'toff_min', 2e-7); this.tRestart = num(p, 't_restart', 50e-6); this.iq = num(p, 'iq', 2e-3); this.tonAuto = num(p, 'ton_auto', 0) > 0.5; this.fswV = num(p, 'fsw_v', 0);
    this.dutyAvg = 0; this.run = false; this.uv = false; this.enOn = false; this.on = false; this.tStart = 0; this.tTick = 0; this.tNext = Infinity; this.tOn = -1; this.tOff = -1; this.tAcc = 0; this.cycles = 0;
    if (prev) this.restore(prev);
    this.built = true;
  }
  v(c: Ctx, k: number) { return k < 0 ? 0 : nv(c, this.n[k]) - nv(c, this.n[GND]); }
  vrefAt(t: number) { return !this.run ? 0 : this.ssTime <= 0 ? this.vref : this.vref * Math.min(Math.max((t - this.tStart) / this.ssTime, 0), 1); }
  enabled(c: Ctx): [boolean, boolean] {
    const vin = this.v(c, VIN), uv = this.uv ? vin > this.uvOff : vin > this.uvOn;
    return [uv, this.en < 0 || hyst(this.v(c, this.en), 1.2, 0.1, this.enOn)];
  }
  dcmd(c: Ctx) { return (this.v(c, this.comp) - 0.5) / this.vramp; }
  csTh(c: Ctx, t: number) { return this.mode === 'led' ? this.vcs : smin((this.v(c, this.comp) - 1.4) / this.csGain, this.csLimit, 1e-3) - this.slope * Math.max(t - this.tTick, 0); }
  llcPeriod(c: Ctx) { const k = Math.min(Math.max(this.dcmd(c), 0), 1); return 1 / (this.fmax - (this.fmax - this.fmin) * k); }
  /** the comparator-driven transition at (x, t): the new state, or null */
  comparator(c: Ctx, t: number): boolean | null {
    if (!this.run) return null;
    const blanked = t < this.tOn + this.blank;
    if (this.on) {
      const cs = this.v(c, this.cs);
      let off = false;
      switch (this.mode) {
        case 'vmode': off = (t - this.tTick) / this.tPer >= this.dcmd(c) || (!blanked && cs > this.csLimit); break;
        case 'cmode': case 'led': case 'qr': off = !blanked && cs > this.csTh(c, t); break;
        case 'hyst': off = this.v(c, this.fb) > this.vrefAt(t) + 0.5 * this.vhys; break;
        case 'pfc': off = !blanked && cs > this.csLimit; break;
        default: off = false;
      }
      return off ? false : null;
    }
    if (t < this.tOff + this.toffMin) return null;
    let on = false;
    switch (this.mode) {
      case 'hyst': on = this.v(c, this.fb) < this.vrefAt(t) - 0.5 * this.vhys; break;
      case 'cot': on = this.v(c, this.fb) < this.vrefAt(t); break;
      case 'pfc': case 'qr': on = this.v(c, this.rt) < this.zcdTh && t >= this.tOn + 1 / this.fmax; break;
      default: on = false;
    }
    return on ? true : null;
  }
  tonNow() { return this.tonAuto ? Math.max(this.dutyAvg * this.tPer, this.ton) : this.ton; }
  switch(t: number, on: boolean, dc: boolean) {
    if (on === this.on && !dc) return false;
    this.on = on;
    if (on) {
      // the duty of the cycle that ends here, into a mean over 16 cycles
      if (this.tonAuto && this.tOn >= 0 && this.tOff > this.tOn && t > this.tOn) this.dutyAvg += ((this.tOff - this.tOn) / (t - this.tOn) - this.dutyAvg) / 16;
      this.tOn = t; this.cycles++;
    } else this.tOff = t;
    let ch = this.gate.set(t, on, 0, dc);
    if (this.hs) {
      const [ho, lo] = this.hs;
      if (on) { if (lo.set(t, false, 0, dc)) ch = true; if (ho.set(t, true, dc ? 0 : this.dt, dc)) ch = true; }
      else { if (ho.set(t, false, 0, dc)) ch = true; if (lo.set(t, this.run, dc ? 0 : this.dtLo, dc)) ch = true; } // synchronous rectifier / LLC low side
    }
    return ch;
  }
  /** the time-driven transitions at an accepted t (ticks, max duty, on-time ends) */
  timed(c: Ctx, t: number) {
    const eps = 1e-15 + 1e-12 * Math.abs(t);
    let ch = false;
    switch (this.mode) {
      case 'vmode': case 'cmode': case 'led':
        if (t >= this.tNext - eps) {
          this.tTick = this.tNext;
          if (this.fswV > 0 && this.rt >= 0) this.tPer = 1 / Math.min(Math.max(this.fswV * this.v(c, this.rt), 1e3), 2e7);
          this.tNext = this.tTick + this.tPer;
          const go = this.mode === 'vmode' ? this.dcmd(c) > Math.max(this.dmin, 1e-3) : this.mode === 'cmode' ? this.v(c, this.comp) > 1.45 : true;
          if (this.switch(t, go, false)) ch = true;
        } else if (this.on && t >= this.tTick + this.dmax * this.tPer - eps) { if (this.switch(t, false, false)) ch = true; }
        break;
      case 'cot': if (this.on && t >= this.tOn + this.tonNow() - eps && this.switch(t, false, false)) ch = true; break;
      case 'pfc': {
        const ton = this.ton * Math.min(Math.max(this.dcmd(c), 0), 1);
        if (this.on && t >= this.tOn + Math.max(ton, this.blank) - eps) { if (this.switch(t, false, false)) ch = true; }
        else if (!this.on && t >= this.tOff + this.tRestart - eps && this.dcmd(c) > 0) { if (this.switch(t, true, false)) ch = true; }
        break;
      }
      case 'qr':
        if (this.on && t >= this.tOn + this.dmax / this.fmin - eps) { if (this.switch(t, false, false)) ch = true; }
        else if (!this.on && t >= this.tOff + this.tRestart - eps) { if (this.switch(t, true, false)) ch = true; }
        break;
      case 'llc':
        if (t >= this.tNext - eps) {
          const half = 0.5 * this.llcPeriod(c);
          this.tTick = this.tNext; this.tNext = this.tTick + half;
          const on = !this.on;
          if (this.switch(t, on, false)) ch = true;
          // complementary half-bridge: both phases with dead time
          if (this.hs) {
            const [ho, lo] = this.hs, d = this.dt;
            if (ho.set(t, on, on ? d : 0, false)) ch = true;
            if (lo.set(t, !on, on ? 0 : this.dtLo, false)) ch = true;
          }
        }
        break;
      default: break;
    }
    return ch;
  }
  stop(t: number, dc: boolean) {
    this.tNext = Infinity;
    let ch = this.switch(t, false, dc);
    if (this.hs) { const [ho, lo] = this.hs; if (ho.set(t, false, 0, dc)) ch = true; if (lo.set(t, false, 0, dc)) ch = true; }
    return ch;
  }
  stampA(c: Ctx) {
    if (!this.ok) return;
    for (const [a, b, g] of this.pulls) stG(c, this.n[a], this.n[b], g);
  }
  /** common.rs FdLim: the COMP block's linearisation point, COMP - GND moved at most 1 V per iteration (noncon when it is) */
  fdPoint(c: Ctx) {
    const nd = [this.n[this.comp], this.n[this.fb], this.n[GND]], v = this.fdV;
    for (let k = 0; k < 3; k++) v[k] = nv(c, nd[k]);
    this.fd.apply(v);
    return this.fd.limited;
  }
  limitLoad(c: Ctx, _pred: boolean) {
    if (!this.ok || this.comp < 0) return false;
    const lim = this.fdPoint(c);
    this.fdFresh = true;
    return lim;
  }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    this.gate.stamp(c);
    if (this.hs) { this.hs[0].stamp(c); this.hs[1].stamp(c); }
    if (this.comp >= 0) {
      // the iterations without a limiting pass first (the DC solve's first) limit here
      if (!this.fdFresh) this.fdPoint(c);
      this.fdFresh = false;
      // the operating point is the start-up state: soft start not begun, reference at 0
      const vr = c.dc ? 0 : this.vrefAt(c.t), gm = this.gm, go = this.go;
      fdStamp(c, [this.n[this.comp], this.n[this.fb], this.n[GND]], this.fdV, (v, i) => eaI(gm, go, vr, v, i));
    }
    // ctrl.rs supply: the quiescent current, smooth at low voltage
    const a = this.n[VIN], b = this.n[GND], v = nv(c, a) - nv(c, b), th = Math.tanh(v / 0.3), gg = this.iq * (1 - th * th) / 0.3;
    stG(c, a, b, gg); stI(c, a, b, this.iq * th - gg * v);
  }
  event(c: Ctx) {
    if (!this.ok || c.dc) return false;
    const [uv, en] = this.enabled(c);
    return uv !== this.uv || en !== this.enOn || this.comparator(c, c.t) !== null;
  }
  accept(c: Ctx) {
    if (!this.ok) return;
    const t = c.t, dc = !!c.dc;
    this.tAcc = t;
    const [uv, en] = this.enabled(c);
    let ch = false;
    if (uv !== this.uv || en !== this.enOn || dc) {
      this.uv = uv; this.enOn = en;
      const run = uv && en;
      if (run !== this.run || dc) {
        this.run = run;
        // the operating point is the switch-off state at t = 0: start-up (soft start) happens in the transient
        if (run) { this.tStart = t; this.tNext = t; this.tOn = -1; this.tOff = -1; this.dutyAvg = 0; } else this.stop(t, dc);
        ch = true;
      }
    }
    if (dc) {
      // the operating point is the off state of the switch (GATE low)
      if (this.switch(t, false, true)) ch = true;
      if (this.run && (this.mode === 'hyst' || this.mode === 'cot' || this.mode === 'pfc' || this.mode === 'qr')) this.tNext = Infinity;
    } else if (this.run) {
      if (this.timed(c, t)) ch = true;
      const s = this.comparator(c, t);
      if (s !== null && this.switch(t, s, false)) ch = true;
    }
    if (ch) this.changed = true;
    this.pins(c);
  }
  nextBreakpoint(t: number) {
    let b = this.gate.e.nextBreakpoint(t);
    if (this.hs) b = Math.min(b, this.hs[0].e.nextBreakpoint(t), this.hs[1].e.nextBreakpoint(t));
    if (!this.run) return b;
    const cnd = (x: number) => { if (x > t + 1e-15) b = Math.min(b, x); };
    if (Number.isFinite(this.tNext)) cnd(this.tNext);
    if (this.ssTime > 0) cnd(this.tStart + this.ssTime);
    if (this.on) {
      cnd(this.tOn + this.blank);
      if (this.mode === 'vmode' || this.mode === 'cmode' || this.mode === 'led') cnd(this.tTick + this.dmax * this.tPer);
      else if (this.mode === 'cot') cnd(this.tOn + this.tonNow());
      else if (this.mode === 'qr') cnd(this.tOn + this.dmax / this.fmin);
    } else {
      cnd(this.tOff + this.toffMin);
      if (this.mode === 'pfc' || this.mode === 'qr') { cnd(this.tOff + this.tRestart); cnd(this.tOn + 1 / this.fmax); }
    }
    return b;
  }
  // the pfc on-time depends on COMP: sample it at least 20 times per on-time
  maxStep() { return this.mode === 'pfc' && this.on ? this.ton / 20 : Infinity; }
  pins(c: Ctx) {
    const out = this.n.map(() => 0);
    this.gate.currents(c, this.tAcc, out);
    if (this.hs) { this.hs[0].currents(c, this.tAcc, out); this.hs[1].currents(c, this.tAcc, out); }
    for (const [a, b, g] of this.pulls) { const i = (nv(c, this.n[a]) - nv(c, this.n[b])) * g; out[a] += i; out[b] -= i; }
    if (this.comp >= 0) {
      const i = [0, 0, 0];
      eaI(this.gm, this.go, this.vrefAt(this.tAcc), [nv(c, this.n[this.comp]), nv(c, this.n[this.fb]), nv(c, this.n[GND])], i);
      out[this.comp] += i[0]; out[GND] += i[2];
    }
    const iq = this.iq * Math.tanh((nv(c, this.n[VIN]) - nv(c, this.n[GND])) / 0.3);
    out[VIN] += iq; out[GND] -= iq;
    this.pinI = out;
  }
  extra(): Record<string, number> | null {
    if (!this.ok) return null;
    const o: Record<string, number> = { on: +this.on, vref: this.vrefAt(this.tAcc), cycles: this.cycles };
    // the gate's duty and period (and the synchronous HO / LO pair's), under the pin names (ctrl_pwm.rs readouts)
    this.gate.duty.put(this.tAcc, 'GATE', o);
    if (this.hs) { this.hs[0].duty.put(this.tAcc, 'HO', o); this.hs[1].duty.put(this.tAcc, 'LO', o); }
    return o;
  }
  // a topology edit must not restart the converter (soft start, cycle timing, gate level)
  save() {
    if (!this.ok) return null;
    const v = [+this.run, +this.uv, +this.enOn, +this.on, this.tStart, this.tTick, this.tNext, this.tOn, this.tOff, this.cycles];
    for (const o of [this.gate, ...(this.hs ?? [])]) v.push(o.e.from, o.e.target, o.e.t0);
    v.push(this.dutyAvg);
    return v;
  }
  restore(s: any) {
    if (!this.ok || !Array.isArray(s) || s.length < 13) return;
    this.run = s[0] !== 0; this.uv = s[1] !== 0; this.enOn = s[2] !== 0; this.on = s[3] !== 0;
    [this.tStart, this.tTick, this.tNext, this.tOn, this.tOff, this.cycles] = s.slice(4, 10);
    const set = (o: Out, k: number) => { o.e.from = s[k]; o.e.target = s[k + 1]; o.e.t0 = s[k + 2]; };
    set(this.gate, 10);
    if (this.hs && s.length >= 19) { set(this.hs[0], 13); set(this.hs[1], 16); }
    if (s.length === (this.hs ? 20 : 14)) this.dutyAvg = s[s.length - 1];
  }
  // a turned-down step keeps the limiter as the solve left it (the Rust FdLim is not part of the step's state)
  snap() { return null; }
  unsnap(_s: any) {}
}

export const DEVICES: Record<string, DevCtor> = { pwmctl: PwmCtl, ledctl: PwmCtl };
export const DISCRETE = ['pwmctl', 'ledctl'];
/** ctrl.rs dc_info: every pin tied to the ground pin through the model */
export function dcGroups(part: BscPart): number[][] | null {
  return part.type === 'pwmctl' || part.type === 'ledctl' ? [Array.from({ length: part.pins.length }, (_, i) => i)] : null;
}
