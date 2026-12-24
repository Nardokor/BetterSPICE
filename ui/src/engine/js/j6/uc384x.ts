// uc384x: the UC3842 / UC3843 family of peak-current-mode PWM controllers, crates/bs-engine/src/devices/ext/ctrl_uc.rs
// Uc384x line for line, pin for pin (COMP, FB, CS, RTCT, GND, OUT, VCC, VREF). The live view's stand-in for the vendor
// UC384x subcircuits (a subckt whose equiv has this type). UVLO on VCC (uvlo_on / uvlo_off; below it the output is low,
// VREF is ref_roff to GND and VCC draws iq_off, above it iq_on), the VCC clamp vz / rz, VREF behind ref_rout with its
// smooth current limit and line regulation, the transconductance error amplifier into COMP (ea_rout, ea_cout, the source /
// sink limits, COMP held between ea_vlo and ea_vhi), the RT/CT oscillator (at osc_hi the part sinks idis after osc_td as a
// first-order lag of osc_tau until RTCT falls to osc_lo, then off over osc_tau_off), the PWM latch (set during a discharge
// while the current comparator is released, reset wins when V(CS) rises 2 mV above the threshold, from 2 mV below 0 V with
// COMP pulled to cs_off or below: beta hunt HK2), the output turned on
// td_on after the discharge and off tpd after the trip, the totem-pole output over out_tr. Every block is one Newton stamp by
// forward differences (device.rs FdBlock); the comparator and oscillator thresholds are located as events.
import type { BscPart } from '../../types';
import { Dev, Edge, nv, fdStamp, type Ctx, type LteRec, type ParamSpec } from '../devices';
import type { DevCtor } from './index';
import { num, pos, Cap2 } from '../j1/common';
import { solCtx } from './common-b';
import { DutyMeter } from '../dutyMeter';

const COMP = 0, FB = 1, CS = 2, RTCT = 3, GND = 4, OUT = 5, VCC = 6, VREF = 7;
/** Leak of the high-impedance inputs (FB, CS, RTCT) to GND, keeping an unconnected pin defined. */
const G_LEAK = 1e-9;

interface UcP {
  uvlo_on: number; uvlo_off: number; iq_off: number; iq_on: number; vz: number; rz: number; vref: number; ref_rout: number; ref_ilim: number;
  ref_roff: number; ref_lnr: number; ref_vnom: number; ea_gm: number; ea_rout: number; ea_cout: number; ea_isrc: number; ea_isink: number;
  ea_vhi: number; ea_vlo: number; ea_ratio: number; cs_off: number; cs_gain: number; cs_max: number; tpd: number; td_on: number; osc_hi: number;
  osc_lo: number; idis: number; osc_td: number; osc_tau: number; osc_tau_off: number; vser: number; ron_hi: number; ron_lo: number; roff_hi: number;
  roff_lo: number; out_tr: number; half: number;
}
/** UcP::of: the datasheet typical values as defaults (UC3843, TI SLUS223) */
function ucP(p: BscPart): UcP {
  const n = (k: string, d: number) => num(p, k, d);
  const uvlo_on = n('uvlo_on', 8.4);
  return {
    uvlo_on, uvlo_off: n('uvlo_off', Math.max(uvlo_on - 0.8, 0)), iq_off: n('iq_off', 5e-4), iq_on: n('iq_on', 11e-3), vz: n('vz', 34), rz: n('rz', 10),
    vref: n('vref', 5), ref_rout: n('ref_rout', 0.3), ref_ilim: n('ref_ilim', 0.1), ref_roff: n('ref_roff', 1e5), ref_lnr: n('ref_lnr', 0), ref_vnom: n('ref_vnom', 12),
    ea_gm: n('ea_gm', 1.26), ea_rout: n('ea_rout', 25e3), ea_cout: n('ea_cout', 5e-12), ea_isrc: n('ea_isrc', 0.8e-3), ea_isink: n('ea_isink', 6e-3),
    ea_vhi: n('ea_vhi', 6), ea_vlo: n('ea_vlo', 0.7), ea_ratio: n('ea_ratio', 0.5), cs_off: n('cs_off', 1.4), cs_gain: n('cs_gain', 3), cs_max: n('cs_max', 1),
    tpd: n('tpd', 1.5e-7), td_on: n('td_on', 5e-8), osc_hi: n('osc_hi', 2.8), osc_lo: n('osc_lo', 1.1), idis: n('idis', 8.3e-3), osc_td: n('osc_td', 0),
    osc_tau: n('osc_tau', 1e-8), osc_tau_off: n('osc_tau_off', num(p, 'osc_tau', 1e-8)), vser: n('vser', 1.2), ron_hi: n('ron_hi', 2), ron_lo: n('ron_lo', 6),
    roff_hi: n('roff_hi', 1e5), roff_lo: n('roff_lo', 3e5), out_tr: n('out_tr', 2e-8), half: n('half', 0),
  };
}
/** Smooth limit of x to +-lim (the shape of the vref ilim): x / (1 + (x / lim)^4)^(1/4) */
function lim4(x: number, lim: number) { const r = x / lim; return x / Math.sqrt(Math.sqrt(1 + r * r * r * r)); }

/** ctrl_uc.rs currents: the currents into the part at its pins for pin voltages v (absolute), with the discrete state run,
 *  the discharge weight wd and the output weight wo (0..1) */
function currents(p: UcP, v: ArrayLike<number>, run: boolean, wd: number, wo: number, i: { [k: number]: number }) {
  const g = v[GND];
  const vc = v[COMP] - g, vfb = v[FB] - g, vcs = v[CS] - g, vt = v[RTCT] - g, vo = v[OUT] - g, vcc = v[VCC] - g, vr = v[VREF] - g;
  const add = (k: number, x: number) => { i[k] += x; i[GND] -= x; };
  // supply: quiescent current (smooth at 0 V) and the clamp
  const iq = run ? p.iq_on : p.iq_off;
  add(VCC, iq * Math.tanh(vcc / 0.3) + pos(vcc - p.vz, 0.05) / p.rz);
  // inputs
  add(FB, G_LEAK * vfb);
  add(CS, G_LEAK * vcs);
  add(RTCT, G_LEAK * vt);
  // VREF: on above UVLO (current from VCC), else a resistance to GND
  if (run) {
    const vset = p.ref_lnr !== 0 ? p.vref + p.ref_lnr * (vcc - p.ref_vnom) : p.vref;
    const iout = lim4((vset - vr) / p.ref_rout, p.ref_ilim);
    i[VREF] -= iout;
    i[VCC] += iout;
  } else add(VREF, vr / p.ref_roff);
  // error amplifier
  let ic = vc / p.ea_rout + (pos(vc - p.ea_vhi, 0.05) - pos(p.ea_vlo - vc, 0.05)) * 10;
  if (run) {
    const x = p.ea_gm * (p.ea_ratio * vr - vfb);
    ic -= x > 0 ? lim4(x, p.ea_isrc) : lim4(x, p.ea_isink);
  }
  add(COMP, ic);
  // oscillator discharge (fades out at 0 V so it never pulls RTCT below GND)
  if (wd > 0) add(RTCT, p.idis * wd * Math.tanh(Math.max(vt, 0) / 0.05));
  // output stage
  const ih = wo / p.ron_hi * (vcc - p.vser - vo) + (1 - wo) / p.roff_hi * (vcc - vo);
  const il = ((1 - wo) / p.ron_lo + wo / p.roff_lo) * vo;
  i[VCC] += ih;
  i[OUT] += il - ih;
  i[GND] -= il;
}

/** ctrl_uc.rs Lag: a first-order lag from `from` towards `target`, starting at t0 (an RC-filtered step) */
class Lag {
  constructor(public from: number, public target: number, public t0: number, public tau: number) {}
  value(t: number) { return t <= this.t0 ? this.from : this.target + (this.from - this.target) * Math.exp(-(t - this.t0) / this.tau); }
  /** head for v from `delay` after t with the time constant tau, starting from the present value */
  go(t: number, delay: number, v: number, tau: number) { this.from = this.value(t); this.target = v; this.t0 = t + Math.max(delay, 0); this.tau = Math.max(tau, 1e-15); }
  nextBreakpoint(t: number) { return t < this.t0 - 1e-18 ? this.t0 : Infinity; }
}

class Uc384x extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; perStep = true; rust = true;
  // the COMP capacitor's charge, the discrete decisions, pin currents and readouts are the solution's (engine.rs
  // load_states_at_solution; xs is the stamp context's x)
  ok = true;
  pp: UcP = ucP({ id: '', type: 'uc384x', pins: [], p: {} } as unknown as BscPart);
  cout: Cap2 | null = null;
  run = false; q = false; dis = false;
  /** this oscillator period gives no pulse (half) */
  skip = false;
  ed = new Lag(0, 0, -1, 1e-8);
  eo = new Edge(0, 2e-8);
  /** OUT's duty and period, for the readouts */
  duty = new DutyMeter();
  tAcc = 0; cycles = 0; built = false;
  xs: Float64Array | null = null;
  fdV: number[] = [0, 0, 0, 0, 0, 0, 0, 0];
  ro = { comp: 0, csTh: 0 };
  setup() {
    const prev = this.built ? this.save() : null;
    this.ok = this.n.length === 8;
    this.loadDiags = this.ok ? [] : [{ code: 'E_PARAM', message: `${this.id} (uc384x) needs 8 pins, has ${this.n.length}.`, fix: `Wire ${this.id} with pins COMP, FB, CS, RTCT, GND, OUT, VCC, VREF.` }];
    if (!this.ok) { this.open = true; return; }
    const pp = this.pp = ucP(this.part);
    this.cout = new Cap2(this.n[COMP], this.n[GND]);
    this.run = false; this.q = false; this.dis = false; this.skip = pp.half > 0.5; // the first pulse comes with half too
    this.ed = new Lag(0, 0, -1, Math.max(pp.osc_tau, 1e-15));
    this.eo = new Edge(0, pp.out_tr);
    this.tAcc = 0; this.cycles = 0;
    if (prev) this.restore(prev);
    this.built = true;
  }
  v(c: Ctx, k: number) { return nv(c, this.n[k]) - nv(c, this.n[GND]); }
  uv(c: Ctx) { const vcc = this.v(c, VCC); return this.run ? vcc > this.pp.uvlo_off : vcc > this.pp.uvlo_on; }
  /** the current comparator's threshold */
  csTh(c: Ctx) { const p = this.pp; return Math.min(Math.max((this.v(c, COMP) - p.cs_off) / p.cs_gain, 0), p.cs_max); }
  /** the PWM comparator's output (high resets the latch): CS 2 mV above the threshold; with COMP at or below the two diode
   *  drops cs_off from 2 mV below 0 V (TI SLUS223 7.3.8, the shutdown by pulling COMP low: CS at 0 V gives no pulse) */
  csTrip(c: Ctx) { const margin = this.v(c, COMP) <= this.pp.cs_off ? -2e-3 : 2e-3; return this.v(c, CS) > this.csTh(c) + margin; }
  stampA(c: Ctx) { if (this.ok && this.pp.ea_cout > 0) this.cout!.stampA(c, this.pp.ea_cout); }
  stampZ(c: Ctx) { if (this.ok && this.pp.ea_cout > 0) this.cout!.stampZ(c, this.pp.ea_cout); }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    this.xs = c.x;
    const p = this.pp, run = this.run, wd = this.ed.value(c.t), wo = this.eo.value(c.t), v = this.fdV;
    for (let k = 0; k < 8; k++) v[k] = nv(c, this.n[k]);
    fdStamp(c, this.n, v, (vv, i) => currents(p, vv, run, wd, wo, i));
  }
  event(c: Ctx) {
    if (!this.ok || c.dc) return false;
    if (this.uv(c) !== this.run) return true;
    if (!this.run) return false;
    const vt = this.v(c, RTCT), p = this.pp;
    return (!this.dis && vt > p.osc_hi) || (this.dis && vt < p.osc_lo) || (this.q && this.csTrip(c)) || (this.dis && !this.q && !this.csTrip(c));
  }
  accept(cl: Ctx) {
    if (!this.ok) return;
    // the capacitor and the rest at the solution
    if (this.pp.ea_cout > 0) this.cout!.accept(cl, this.pp.ea_cout);
    const c = solCtx(cl, this.xs);
    if (this.decide(c)) this.changed = true;
    // the output's duty and period for the readouts (nothing solved depends on it): ctrl_uc.rs accept
    this.duty.watch(this.eo, !!c.dc);
    this.pins(c);
  }
  decide(c: Ctx): boolean {
    const t = c.t, p = this.pp;
    this.tAcc = t;
    const run = this.uv(c);
    let ch = false;
    if (c.dc) {
      // the operating point is the start-up state: latch reset, oscillator charging, output low
      ch = run !== this.run || this.q || this.dis;
      this.run = run; this.q = false; this.dis = false;
      this.ed = new Lag(0, 0, -1, this.ed.tau);
      const tr = this.eo.tr;
      this.eo = new Edge(0, tr); this.eo.t0 = -1;
      return ch;
    }
    if (run !== this.run) {
      this.run = run;
      ch = true;
      if (!run) {
        this.q = false; this.dis = false;
        this.ed.go(t, 0, 0, p.osc_tau_off);
        this.eo.go(t, 0);
        return ch;
      }
    }
    if (!this.run) return ch;
    const vt = this.v(c, RTCT);
    if (!this.dis && vt > p.osc_hi) {
      // discharge: the latch is set (unless the current comparator holds it reset), the output is held low
      this.dis = true;
      this.skip = p.half > 0.5 && !this.skip;
      this.ed.go(t, p.osc_td, 1, p.osc_tau);
      this.q = !this.csTrip(c);
      this.eo.go(t, 0);
      ch = true;
    } else if (this.dis && vt < p.osc_lo) {
      // the oscillator pulse ends: a latch the current comparator released during it is set (below)
      if (!this.q && !this.csTrip(c)) this.q = true;
      this.dis = false;
      this.ed.go(t, 0, 0, p.osc_tau_off);
      if (this.q && !this.skip) { this.eo.goDelayed(t, p.td_on, 1); this.cycles += 1; }
      ch = true;
    }
    // the oscillator pulse sets the latch as long as the current comparator does not reset it (reset wins)
    if (this.dis && !this.q && !this.csTrip(c)) { this.q = true; ch = true; }
    if (this.q && this.csTrip(c)) {
      this.q = false;
      if (!this.dis) this.eo.goDelayed(t, p.tpd, 0);
      ch = true;
    }
    return ch;
  }
  lte(cl: Ctx, o: LteRec) { if (this.ok && this.pp.ea_cout > 0) this.cout!.rec(cl, o, this.pp.ea_cout); }
  nextBreakpoint(t: number) { return this.ok ? Math.min(this.ed.nextBreakpoint(t), this.eo.nextBreakpoint(t)) : Infinity; }
  pins(c: Ctx) {
    const out = this.n.map(() => 0), v = this.n.map(k => nv(c, k));
    currents(this.pp, v, this.run, this.ed.value(this.tAcc), this.eo.value(this.tAcc), out);
    if (this.pp.ea_cout > 0) { const ic = this.cout!.current(); out[COMP] += ic; out[GND] -= ic; }
    this.pinI = out;
    this.ro.comp = this.v(c, COMP); this.ro.csTh = this.csTh(c);
  }
  extra(): Record<string, number> | null {
    if (!this.ok) return null;
    const o: Record<string, number> = { on: this.eo.target > 0.5 ? 1 : 0, run: this.run ? 1 : 0, comp: this.ro.comp, cs_th: this.ro.csTh, cycles: this.cycles };
    this.duty.put(this.tAcc, 'OUT', o);
    return o;
  }
  save() {
    const b = (x: boolean) => (x ? 1 : 0);
    return [b(this.run), b(this.q), b(this.dis), this.cycles, this.ed.from, this.ed.target, this.ed.t0, this.eo.from, this.eo.target, this.eo.t0, b(this.skip)];
  }
  restore(s: any) {
    if (!Array.isArray(s) || s.length < 10) return;
    this.run = s[0] !== 0; this.q = s[1] !== 0; this.dis = s[2] !== 0;
    this.cycles = s[3];
    this.ed = new Lag(s[4], s[5], s[6], Math.max(s[5] > 0.5 ? this.pp.osc_tau : this.pp.osc_tau_off, 1e-15));
    const tr = this.eo.tr;
    this.eo = new Edge(s[7], tr); this.eo.target = s[8]; this.eo.t0 = s[9];
    if (s.length > 10) this.skip = this.pp.half > 0.5 && s[10] !== 0;
  }
}

export const DEVICES: Record<string, DevCtor> = { uc384x: Uc384x };
export const DISCRETE = ['uc384x'];
/** ctrl.rs dc_info: every pin tied to the ground pin through the model */
export function dcGroups(part: BscPart): number[][] | null {
  return part.type === 'uc384x' ? [Array.from({ length: part.pins.length }, (_, i) => i)] : null;
}
