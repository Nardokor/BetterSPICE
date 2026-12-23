// boostic, charger, batprot, psu_module and offline: crates/bs-engine/src/devices/ext/power2.rs BoostIc, Charger, Batprot,
// PsuModule and Offline line for line, with the 1 nS leaks power2.rs build gives the pins they read but do not drive
// (common.rs WithLeaks: boostic FB, charger TEMP and CE, batprot CS and TD, each to GND).
// - boostic (async: SW GND FB EN VIN, sync: and VOUT): peak current mode at fsw. A clock tick samples FB once (a PI loop:
//   integ += e ilim period / 1e-4, icmd = 2 ilim e + integ, both clamped to [0, ilim + the whole slope ramp]) and closes the low side switch
//   (common.rs Contact, ron to 10 MOhm over 5 ns); it opens at the command less the slope ramp after 60 ns of blanking, at
//   ilim (both located as events) or at dmax. sync: the rectifier is complementary with 10 ns of dead time, the body diodes
//   carry the current between. Soft start ramps vref over ss_time, EN > 1.2 V and VIN > 2 V enable it (an event), EN has
//   1 MOhm to GND, the supply 0.5 mA tanh(V / 0.3).
// - charger (tp4056: TEMP PROG GND VCC BAT STDBY CHRG CE, mcp73831: STAT VSS VBAT VDD PROG): constant current k_prog /
//   R(PROG) (PROG held at 1 V), a tenth of it below v_trickle, constant voltage vfloat through 50 mOhm, dropout 0.3 ohm and
//   the thermal fold-back to (t_reg - t_amb) / rth in the pass element, all as smooth minima. Off / charging / done: input
//   lost or back is an event, termination below i_term and recharge 150 mV under vfloat wait out a 1 ms deglitch. The
//   status pins pull 50 ohm low, BAT has 100 nF, the supply 0.3 mA.
// - batprot (OD CS OC TD VCC GND): overdischarge, overcurrent (CS against v_ocp, a short over v_sc at once) and overcharge,
//   each with its delay and 100 mV (overcurrent: half) of hysteresis, the OD and OC gates Norton drives of 1 kOhm between
//   VCC and GND over a 1 us edge, the supply 3 uA.
// - psu_module (dcdc: VIN GND VOUT EN, dcdc_iso: VIN+ VIN- VOUT+ VOUT-, acdc: L N V+ V-): vout behind rout while the input is
//   within range (and EN, 100 kOhm to VIN, above 1 V), the input drawing the output power over eff (acdc: a conductance on
//   the mains of P / (eff Vrms^2) from a 50 ms peak detector, max step 1 ms), the switching ripple when the step resolves
//   it, W_SUPPLY / W_RATING once.
// - offline (buck: D S FB BP, flyback: D S FB VDD): averaged ON / OFF control, the switch passing clamp(0.2 e + C, 0,
//   ilim / 2) from D to S within its headroom over rds_on, C an internal integrator (tau 1 ms, 0.02 A per V s), the supply
//   pin regulated to 5.85 V (flyback 10 V) from D through 1 kOhm.
import type { BscPart } from '../../types';
import { Dev, Edge, nv, stG, stI, at, row, ag0, qhist, recState, fdStamp, sigmoid, smin2, smax2, type Ctx, type FdOut, type LteRec, type ParamSpec } from '../devices';
import type { DevCtor } from './index';
import { num, Contact, CLed, Cap2, eng } from '../j1/common';
import { supplyStamp, supplyI, driveStamp, driveI, rating, type Wd } from '../j4/bcommon';

/** tables.rs names: the pin names of a power2 type's variant (the "*" entry for any other variant) */
const TABLE: Record<string, Record<string, string[]>> = {
  boostic: { '*': ['SW', 'GND', 'FB', 'EN', 'VIN'], async: ['SW', 'GND', 'FB', 'EN', 'VIN'], sync: ['SW', 'GND', 'FB', 'EN', 'VIN', 'VOUT'] },
  charger: { '*': ['TEMP', 'PROG', 'GND', 'VCC', 'BAT', 'STDBY', 'CHRG', 'CE'], tp4056: ['TEMP', 'PROG', 'GND', 'VCC', 'BAT', 'STDBY', 'CHRG', 'CE'], mcp73831: ['STAT', 'VSS', 'VBAT', 'VDD', 'PROG'] },
  batprot: { '*': ['OD', 'CS', 'OC', 'TD', 'VCC', 'GND'] },
  psu_module: { '*': ['VIN', 'GND', 'VOUT', 'EN'], dcdc: ['VIN', 'GND', 'VOUT', 'EN'], dcdc_iso: ['VIN+', 'VIN-', 'VOUT+', 'VOUT-'], acdc: ['L', 'N', 'V+', 'V-'] },
  offline: { '*': ['D', 'S', 'FB', 'BP'], buck: ['D', 'S', 'FB', 'BP'], flyback: ['D', 'S', 'FB', 'VDD'] },
};
const names = (p: BscPart) => { const t = TABLE[p.type]; return t[p.variant ?? '*'] ?? t['*']; };
/** common.rs supply_warn with the time */
function supplyWarnT(id: string, v: number, lo: number, hi: number, t: number): Wd {
  const below = v < lo, lim = below ? lo : hi;
  return { code: 'W_SUPPLY', message: `${id} supply is ${eng(v, 'V')}, ${below ? 'below its minimum' : 'above its maximum'} ${eng(lim, 'V')}.`, fix: `Power ${id} from ${eng(lo, 'V')} to ${eng(hi, 'V')}.`, severity: 'warning', time: t };
}

/** The shared frame: the pin table, the WithLeaks leaks, the E_MODEL refusal of a part with the wrong pin count. */
abstract class P2 extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  ok = true; built = false;
  pn: string[] = [];
  leaks: [number, number][] = [];
  ix(s: string) { return this.pn.indexOf(s); }
  /** the pins power2.rs build leaks to the ground pin */
  leakPins(): [string[], string] { return [[], '']; }
  setup() {
    const p = this.part;
    this.pn = names(p);
    this.ok = this.n.length === this.pn.length;
    if (!this.ok) {
      this.loadDiags = [{ code: 'E_MODEL', message: `The JS live engine has no model for ${p.type} variant ${p.variant} with ${this.n.length} pins (${this.id}), so it is left open.`, fix: 'Use the WASM engine or Simulate for this part type.', severity: 'warning' }];
      this.open = true; this.nInternal = 0; return;
    }
    // a value set on a built part rebuilds it with its state (live.rs set_param: these parts have no update)
    const prev = this.built ? this.save() : null;
    const [lp, g] = this.leakPins();
    this.leaks = lp.map(s => [this.ix(s), this.ix(g)] as [number, number]);
    this.build();
    if (prev) this.restore(prev);
    this.built = true;
  }
  abstract build(): void;
  stampA(c: Ctx) { if (this.ok) for (const [a, b] of this.leaks) stG(c, this.n[a], this.n[b], 1e-9); }
  leakI(c: Ctx, out: number[]) { for (const [a, b] of this.leaks) { const i = (nv(c, this.n[a]) - nv(c, this.n[b])) * 1e-9; out[a] += i; out[b] -= i; } }
  /** the state a turned-down step goes back to: only what the stamps change (the junctions' load points) */
  snap(): any { return undefined; }
  unsnap(_s: any) {}
}

// ------------------------------------------------------------------ boostic
class BoostIc extends P2 {
  perStep = true;
  sw = 0; gnd = 1; fb = 2; en = 3; vin = 4; vout = -1;
  lo = new Contact(0, 0, 0.08, 1e7, 5e-9, false); hi: Contact | null = null; body: [CLed, CLed] | null = null;
  vref = 0.6; period = 1 / 1.2e6; ilim = 4; dmax = 0.9; ss = 1e-3;
  on = false; tEn = 0; tCycle = Infinity; tOff = Infinity; integ = 0; duty = 0; swOn = false; icmd = 0; slope = 0; tOn = 0;
  leakPins(): [string[], string] { return [['FB'], 'GND']; }
  build() {
    const p = this.part, n = this.n, sync = p.variant === 'sync';
    this.sw = this.ix('SW'); this.gnd = this.ix('GND'); this.fb = this.ix('FB'); this.en = this.ix('EN'); this.vin = this.ix('VIN');
    const ron = num(p, 'ron', 0.08);
    this.vout = sync ? this.ix('VOUT') : -1;
    this.lo = new Contact(n[this.sw], n[this.gnd], ron, 1e7, 5e-9, false);
    this.hi = sync ? new Contact(n[this.sw], n[this.vout], ron, 1e7, 5e-9, false) : null;
    this.body = sync ? [new CLed(n[this.sw], n[this.vout], 1e-12, 1.3), new CLed(n[this.gnd], n[this.sw], 1e-12, 1.3)] : null;
    this.vref = num(p, 'vref', 0.6); this.period = 1 / num(p, 'fsw', 1.2e6); this.ilim = num(p, 'ilim', 4); this.dmax = num(p, 'dmax', 0.9); this.ss = num(p, 'ss_time', 1e-3);
    this.on = false; this.tEn = 0; this.tCycle = Infinity; this.tOff = Infinity; this.integ = 0; this.duty = 0; this.swOn = false; this.icmd = 0;
    this.slope = num(p, 'slope', 0.3 * num(p, 'ilim', 4) * num(p, 'fsw', 1.2e6)); this.tOn = 0;
  }
  v(c: Ctx, pin: number) { return nv(c, this.n[pin]) - nv(c, this.n[this.gnd]); }
  /** the switch current a -> b at the solution and time t (Contact::current_at) */
  iLo(c: Ctx, t: number) { const k = this.lo, va = nv(c, k.a); return (va - nv(c, k.b)) * k.gx(t, va)[0]; }
  peak(c: Ctx, t: number) { const i = this.iLo(c, t); return i > this.ilim || (t > this.tOn + 6e-8 && i > this.icmd - this.slope * (t - this.tOn)); }
  enabled(c: Ctx) { return this.v(c, this.en) > 1.2 && this.v(c, this.vin) > 2.0; }
  setSw(t: number, on: boolean) {
    this.swOn = on;
    this.lo.go(t, on, 0);
    // synchronous rectifier: complementary with a short dead time
    if (this.hi) { if (on) this.hi.go(t, false, 0); else this.hi.go(t + 10e-9, true, 0); }
  }
  stampA(c: Ctx) {
    if (!this.ok) return;
    super.stampA(c);
    this.lo.stamp(c);
    this.hi?.stamp(c);
    stG(c, this.n[this.en], this.n[this.gnd], 1e-6);
  }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    if (this.body) { this.body[0].stamp(c); this.body[1].stamp(c); }
    supplyStamp(c, this.n[this.vin], this.n[this.gnd], 0.5e-3);
  }
  limitLoad(c: Ctx, _pred: boolean) { if (!this.ok || !this.body) return false; const a = this.body[0].limit(c), b = this.body[1].limit(c); return a || b; }
  converged(c: Ctx) { return !this.body || (this.body[0].converged(c) && this.body[1].converged(c)); }
  event(c: Ctx) {
    if (!this.ok || c.dc) return false;
    return (this.swOn && this.peak(c, c.t)) || this.enabled(c) !== this.on;
  }
  accept(c: Ctx) {
    if (!this.ok) return;
    const t = c.t;
    let ch = false;
    const en = this.enabled(c);
    if (en !== this.on) {
      this.on = en; ch = true;
      if (en) { this.tEn = c.dc ? t - this.ss : t; this.tCycle = t; this.integ = 0; }
      else { this.tCycle = Infinity; this.tOff = Infinity; this.setSw(t, false); }
    }
    if (c.dc) {
      this.lo.accept(t); this.hi?.accept(t);
      if (ch) this.changed = true;
      this.pins(c);
      return;
    }
    const eps = 1e-15 + t * 1e-13;
    if (this.on && t >= this.tCycle - eps) {
      const vr = this.vref * Math.min(Math.max((t - this.tEn) / Math.max(this.ss, 1e-12), 0), 1);
      const e = vr - this.v(c, this.fb);
      const top = this.ilim + this.slope * this.dmax * this.period;
      this.integ = Math.min(Math.max(this.integ + e * this.ilim * this.period / 1e-4, 0), top);
      this.icmd = Math.min(Math.max(2 * this.ilim * e + this.integ, 0), top);
      this.tCycle = t + this.period;
      if (this.icmd > 1e-3 * this.ilim) { this.tOff = t + this.dmax * this.period; this.tOn = t; this.setSw(t, true); }
      else this.tOff = Infinity;
      ch = true;
    }
    if (this.swOn && (t >= this.tOff - eps || this.peak(c, t))) {
      this.duty = Math.min(Math.max((t - this.tOn) / this.period, 0), 1);
      this.tOff = Infinity;
      this.setSw(t, false);
      ch = true;
    }
    if (this.lo.accept(t)) ch = true;
    if (this.hi && this.hi.accept(t)) ch = true;
    if (ch) { this.changed = true; this.matrixChanged = true; }
    this.pins(c);
  }
  nextBreakpoint(t: number) {
    if (!this.ok) return Infinity;
    let b = this.lo.nextBreakpoint(t);
    if (this.hi) b = Math.min(b, this.hi.nextBreakpoint(t));
    for (const x of [this.tCycle, this.tOff, this.tOn + 6e-8]) if (x > t) b = Math.min(b, x);
    return b;
  }
  pins(c: Ctx) {
    const out = this.n.map(() => 0), n = this.n;
    const i = this.lo.current(c);
    out[this.sw] += i; out[this.gnd] -= i;
    if (this.hi) { const ih = this.hi.current(c); out[this.sw] += ih; out[this.vout] -= ih; }
    if (this.body) { const ih = this.body[0].current(c), il = this.body[1].current(c); out[this.sw] += ih - il; out[this.vout] -= ih; out[this.gnd] += il; }
    const iq = supplyI(c, n[this.vin], n[this.gnd], 0.5e-3);
    out[this.vin] += iq; out[this.gnd] -= iq;
    const ie = (nv(c, n[this.en]) - nv(c, n[this.gnd])) * 1e-6;
    out[this.en] += ie; out[this.gnd] -= ie;
    this.leakI(c, out);
    this.pinI = out;
  }
  extra() { return this.ok ? { duty: this.duty } : null; }
  /** a topology edit must not soft-start the converter again */
  save() {
    if (!this.ok) return null;
    const b = (x: boolean) => (x ? 1 : 0);
    return [b(this.on), this.tEn, this.tCycle, this.tOff, this.integ, this.duty, b(this.swOn), this.icmd, this.tOn, b(this.lo.closed()), b(!!this.hi && this.hi.closed())];
  }
  restore(s: any) {
    if (!this.ok || !Array.isArray(s) || s.length < 11) return;
    [this.tEn, this.tCycle, this.tOff, this.integ, this.duty] = [s[1], s[2], s[3], s[4], s[5]];
    this.on = s[0] !== 0; this.swOn = s[6] !== 0; this.icmd = s[7]; this.tOn = s[8];
    this.lo.setNow(s[9] !== 0);
    this.hi?.setNow(s[10] !== 0);
  }
  snap() { return this.body ? [this.body[0].vd, this.body[1].vd] : undefined; }
  unsnap(s: any) { if (this.body && s) { this.body[0].vd = s[0]; this.body[1].vd = s[1]; } }
}

// ------------------------------------------------------------------ charger
const enum Chg { Off, Charging, Done }
interface ChgP { vfloat: number; kProg: number; vTrickle: number; on: boolean; pmax: number }
/** power2.rs chg_i: the currents into [BAT, VCC, GND, PROG] */
function chgI(p: ChgP, v: ArrayLike<number>, i: FdOut) {
  const vb = v[0] - v[2], vc = v[1] - v[2], vp = v[3] - v[2];
  const ip = (1 - vp) / 1;
  const ichg = p.kProg * Math.max(ip, 0) / 1;
  const icc = ichg * (0.1 + 0.9 * sigmoid((vb - p.vTrickle) / 0.02));
  const w = 1e-4 + 1e-3 * ichg;
  const icv = (p.vfloat - vb) / 0.05;
  const ido = (vc - vb) / 0.3;
  const ith = p.pmax / smax2(vc - vb, 0.05, 0.01);
  const ic = p.on ? smax2(smin2(smin2(smin2(icc, icv, w), ido, w), ith, w), 0, w) : 0;
  i[0] = -ic;
  i[1] = ic + ip;
  i[2] = 0;
  i[3] = -ip;
}
/** termination and recharge deglitch (s) */
const CHG_DEGLITCH = 1e-3;
class Charger extends P2 {
  bat = 0; vcc = 0; gnd = 0; prog = 0; stat: [number, boolean][] = []; ce = -1; temp = -1;
  pv: ChgP = { vfloat: 4.2, kProg: 1200, vTrickle: 2.9, on: false, pmax: 1 };
  st = Chg.Off; iTerm = 0.1; vinMin = 4; pend: [Chg, number] | null = null;
  cout = new Cap2(0, 0); fv = [0, 0, 0, 0];
  leakPins(): [string[], string] { return this.part.variant === 'mcp73831' ? [[], ''] : [['TEMP', 'CE'], 'GND']; }
  build() {
    const p = this.part, mcp = p.variant === 'mcp73831', n = this.n;
    [this.bat, this.vcc, this.gnd, this.prog] = mcp ? [this.ix('VBAT'), this.ix('VDD'), this.ix('VSS'), this.ix('PROG')] : [this.ix('BAT'), this.ix('VCC'), this.ix('GND'), this.ix('PROG')];
    this.stat = mcp ? [[this.ix('STAT'), true]] : [[this.ix('CHRG'), true], [this.ix('STDBY'), false]];
    this.ce = mcp ? -1 : this.ix('CE'); this.temp = mcp ? -1 : this.ix('TEMP');
    this.pv = {
      vfloat: num(p, 'vfloat', 4.2), kProg: num(p, 'k_prog', mcp ? 1000 : 1200), vTrickle: num(p, 'v_trickle', 2.9), on: false,
      pmax: Math.max((num(p, 't_reg', 120) - num(p, 't_amb', 25)) / num(p, 'rth', mcp ? 230 : 60), 1e-3),
    };
    this.st = Chg.Off; this.iTerm = num(p, 'i_term', 0.1); this.vinMin = num(p, 'vin_min', 4); this.pend = null;
    this.cout = new Cap2(n[this.bat], n[this.gnd]);
  }
  v(c: Ctx, pin: number) { return nv(c, this.n[pin]) - nv(c, this.n[this.gnd]); }
  allowed(c: Ctx) {
    const vcc = this.v(c, this.vcc);
    const ce = this.ce < 0 || this.v(c, this.ce) > 0.5 * vcc;
    const tempOk = this.temp < 0 || (() => { const vt = this.v(c, this.temp); return vt < 0.05 || (vt > 0.45 * vcc && vt < 0.8 * vcc); })();
    return vcc > this.vinMin && vcc > this.v(c, this.bat) + 0.05 && ce && tempOk;
  }
  nodes() { const n = this.n; return [n[this.bat], n[this.vcc], n[this.gnd], n[this.prog]]; }
  chargeI(c: Ctx): [number, number] {
    const v = this.nodes().map(k => nv(c, k)), i = [0, 0, 0, 0];
    chgI(this.pv, v, i);
    return [i[1], this.pv.kProg * Math.max(-i[3], 0)];
  }
  next(c: Ctx): Chg {
    if (!this.allowed(c)) return Chg.Off;
    const vb = this.v(c, this.bat);
    if (this.st === Chg.Charging) { const [i, ichg] = this.chargeI(c); return vb > this.pv.vfloat - 0.01 && i < this.iTerm * ichg ? Chg.Done : Chg.Charging; }
    if (this.st === Chg.Done) return vb < this.pv.vfloat - 0.15 ? Chg.Charging : Chg.Done;
    return Chg.Charging;
  }
  stampA(c: Ctx) { if (!this.ok) return; super.stampA(c); this.cout.stampA(c, 100e-9); }
  stampZ(c: Ctx) { if (this.ok) this.cout.stampZ(c, 100e-9); }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    const p = this.pv, nd = this.nodes(), v = this.fv;
    for (let k = 0; k < 4; k++) v[k] = nv(c, nd[k]);
    fdStamp(c, nd, v, (x, i) => chgI(p, x, i));
    const charging = this.st === Chg.Charging, done = this.st === Chg.Done;
    for (const [pin, whenChg] of this.stat) stG(c, this.n[pin], this.n[this.gnd], (whenChg ? charging : done) ? 1 / 50 : 1e-9);
    supplyStamp(c, this.n[this.vcc], this.n[this.gnd], 0.3e-3);
  }
  event(c: Ctx) {
    if (!this.ok) return false;
    // input lost / restored is located exactly; termination and recharge wait out the deglitch time instead
    const nx = this.next(c);
    return !c.dc && nx !== this.st && (nx === Chg.Off || this.st === Chg.Off);
  }
  nextBreakpoint(t: number) { return this.ok && this.pend && this.pend[1] + CHG_DEGLITCH > t ? this.pend[1] + CHG_DEGLITCH : Infinity; }
  accept(c: Ctx) {
    if (!this.ok) return;
    let ch = false;
    for (let k = 0; k < 3; k++) {
      const nx = this.next(c);
      if (nx === this.st) { this.pend = null; break; }
      if (nx !== Chg.Off && this.st !== Chg.Off) {
        // the operating point is the start of a charge: it never terminates there
        if (c.dc) break;
        if (this.pend && this.pend[0] === nx) { if (c.t < this.pend[1] + CHG_DEGLITCH * (1 - 1e-9)) break; }
        else { this.pend = [nx, c.t]; break; }
      }
      this.pend = null;
      this.st = nx;
      ch = true;
    }
    this.pv.on = this.st === Chg.Charging;
    this.cout.accept(c, 100e-9);
    if (ch) this.changed = true;
    this.pins(c);
  }
  lte(c: Ctx, o: LteRec) { if (this.ok) this.cout.rec(c, o, 100e-9); }
  pins(c: Ctx) {
    const out = this.n.map(() => 0), v = this.nodes().map(k => nv(c, k)), i = [0, 0, 0, 0];
    chgI(this.pv, v, i);
    out[this.bat] += i[0]; out[this.vcc] += i[1]; out[this.gnd] += i[2]; out[this.prog] += i[3];
    const ic = this.cout.current();
    out[this.bat] += ic; out[this.gnd] -= ic;
    const charging = this.st === Chg.Charging, done = this.st === Chg.Done;
    for (const [pin, whenChg] of this.stat) {
      const ii = (nv(c, this.n[pin]) - nv(c, this.n[this.gnd])) * ((whenChg ? charging : done) ? 1 / 50 : 1e-9);
      out[pin] += ii; out[this.gnd] -= ii;
    }
    const iq = supplyI(c, this.n[this.vcc], this.n[this.gnd], 0.3e-3);
    out[this.vcc] += iq; out[this.gnd] -= iq;
    this.leakI(c, out);
    this.pinI = out;
    this.iChg = i[1];
  }
  iChg = 0;
  extra() { return this.ok ? { state: this.st, i_chg: this.iChg } : null; }
  /** termination latches (done until the battery sags): the charge state survives an edit */
  save() { return this.ok ? [this.st] : null; }
  restore(s: any) {
    if (!this.ok || !Array.isArray(s) || !s.length) return;
    const k = s[0] | 0;
    this.st = k === 1 ? Chg.Charging : k === 2 ? Chg.Done : Chg.Off;
    this.pv.on = this.st === Chg.Charging;
    this.pend = null;
  }
}

// ------------------------------------------------------------------ batprot
class Batprot extends P2 {
  lv = [new Edge(1, 1e-6), new Edge(1, 1e-6)];
  vOc = 4.25; vOd = 2.4; vOcp = 0.15; vSc = 1.35; tOc = 80e-3; tOd = 40e-3; tOcp = 10e-3;
  fault = [false, false, false]; since: (number | null)[] = [null, null, null]; tAcc = 0;
  leakPins(): [string[], string] { return [['CS', 'TD'], 'GND']; }
  build() {
    const p = this.part;
    this.lv = [new Edge(1, 1e-6), new Edge(1, 1e-6)];
    this.vOc = num(p, 'v_oc', 4.25); this.vOd = num(p, 'v_od', 2.4); this.vOcp = num(p, 'v_ocp', 0.15); this.vSc = num(p, 'v_sc', 1.35);
    this.tOc = num(p, 't_oc', 80e-3); this.tOd = num(p, 't_od', 40e-3); this.tOcp = num(p, 't_ocp', 10e-3);
    this.fault = [false, false, false]; this.since = [null, null, null]; this.tAcc = 0;
  }
  /** raw conditions before the delays: undervoltage, overcurrent, overvoltage, short */
  cond(c: Ctx): boolean[] {
    const n = this.n, g = nv(c, n[5]), v = nv(c, n[4]) - g, cs = nv(c, n[1]) - g;
    const uv = this.fault[0] ? v < this.vOd + 0.1 : v < this.vOd;
    const oc = this.fault[1] ? cs > 0.5 * this.vOcp : cs > this.vOcp;
    const ov = this.fault[2] ? v > this.vOc - 0.1 : v > this.vOc;
    return [uv, oc, ov, cs > this.vSc];
  }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    const n = this.n;
    driveStamp(c, n[0], n[4], n[5], 1e-3, this.lv[0].value(c.t), 0);
    driveStamp(c, n[2], n[4], n[5], 1e-3, this.lv[1].value(c.t), 0);
    supplyStamp(c, n[4], n[5], 3e-6);
  }
  event(c: Ctx) {
    if (!this.ok || c.dc) return false;
    const k = this.cond(c);
    return [0, 1, 2].some(q => k[q] !== (this.since[q] !== null) && k[q] !== this.fault[q]) || (k[3] && !this.fault[1]);
  }
  accept(c: Ctx) {
    if (!this.ok) return;
    const t = c.t;
    this.tAcc = t;
    if (c.uic) {
      // The all-zero first point of a uic start is not a settled DC undervoltage (VCC = 0 because every node is at 0 V, not
      // because the cell is flat): the protector starts released, with no fault latched and no delay running. The first
      // transient accept reads the real voltages and starts the DW01A's t_od from there; a solved operating point still
      // latches a fault at once (engine.rs AcceptCtx uic, as batprot's Rust twin).
      this.fault = [false, false, false]; this.since = [null, null, null];
      this.lv = this.lv.map(e => new Edge(1, e.tr));
      this.changed = false;
      this.pins(c);
      return;
    }
    const k = this.cond(c), delays = [this.tOd, this.tOcp, this.tOc];
    let ch = false;
    for (let q = 0; q < 3; q++) {
      if (k[q] && !this.fault[q]) {
        if (this.since[q] === null) this.since[q] = t;
        const s = this.since[q]!;
        if (c.dc || t - s >= delays[q] - 1e-12 || (q === 1 && k[3])) { this.fault[q] = true; ch = true; }
      } else if (!k[q]) {
        this.since[q] = null;
        if (this.fault[q]) { this.fault[q] = false; ch = true; }
      }
    }
    const want = [!(this.fault[0] || this.fault[1]), !this.fault[2]];
    for (let q = 0; q < 2; q++) {
      const v = want[q] ? 1 : 0, e = this.lv[q];
      if (e.target !== v) {
        if (c.dc) this.lv[q] = new Edge(v, 1e-6); else e.go(t, v);
        ch = true;
      }
    }
    if (ch) this.changed = true;
    this.pins(c);
  }
  nextBreakpoint(t: number) {
    if (!this.ok) return Infinity;
    const delays = [this.tOd, this.tOcp, this.tOc];
    let b = Math.min(this.lv[0].nextBreakpoint(t), this.lv[1].nextBreakpoint(t));
    for (let q = 0; q < 3; q++) { const s = this.since[q]; if (s !== null && !this.fault[q] && s + delays[q] > t) b = Math.min(b, s + delays[q]); }
    return b;
  }
  pins(c: Ctx) {
    const out = this.n.map(() => 0), n = this.n;
    for (const [q, pin] of [[0, 0], [1, 2]]) {
      const [i, ih, il] = driveI(c, n[pin], n[4], n[5], 1e-3, this.lv[q].value(this.tAcc), 0);
      out[pin] += i; out[4] += ih; out[5] += il;
    }
    const iq = supplyI(c, n[4], n[5], 3e-6);
    out[4] += iq; out[5] -= iq;
    this.leakI(c, out);
    this.pinI = out;
  }
  extra() { return this.ok ? { od: this.lv[0].target, oc: this.lv[1].target } : null; }
  save() { return null; }
  restore(_s: any) {}
}

// ------------------------------------------------------------------ psu_module
interface PsuP { vout: number; rout: number; eff: number; ok: number }
/** power2.rs psu_i: the currents into [OUT+, OUT-, IN+, IN-] */
function psuI(p: PsuP, v: ArrayLike<number>, i: FdOut) {
  const vo = v[0] - v[1], vi = Math.max(v[2] - v[3], 0.5);
  const io = (vo - p.ok * p.vout) / p.rout + 1e-9 * vo;
  i[0] = io; i[1] = -io;
  const pout = smax2(-io * vo, 0, 1e-6), iin = pout / (p.eff * vi);
  i[2] = iin; i[3] = -iin;
}
class PsuModule extends P2 {
  pp = [0, 1, 2, 3]; en = -1; acdc = false;
  pv: PsuP = { vout: 5, rout: 0.05, eff: 0.75, ok: 0 };
  vinMin = 4.5; vinMax = 5.5; pout = 3; ripple = 0.05; fsw = 65e3; msLast = Infinity; tAcc = 0; peak = 0; pOut = 0; warned = false;
  diags: Wd[] = []; fv = [0, 0, 0, 0];
  build() {
    const p = this.part, v = p.variant ?? 'dcdc', i = (s: string) => this.ix(s);
    if (v === 'dcdc_iso') { this.pp = [i('VOUT+'), i('VOUT-'), i('VIN+'), i('VIN-')]; this.en = -1; }
    else if (v === 'acdc') { this.pp = [i('V+'), i('V-'), i('L'), i('N')]; this.en = -1; }
    else { this.pp = [i('VOUT'), i('GND'), i('VIN'), i('GND')]; this.en = i('EN'); }
    this.acdc = v === 'acdc';
    this.pv = { vout: num(p, 'vout', 5), rout: num(p, 'rout', 0.05), eff: num(p, 'eff', 0.75), ok: 0 };
    this.vinMin = num(p, 'vin_min', this.acdc ? 85 : 4.5); this.vinMax = num(p, 'vin_max', this.acdc ? 265 : 5.5);
    this.pout = num(p, 'pout', 3); this.ripple = Math.max(num(p, 'ripple', 0.05), 0); this.fsw = Math.max(num(p, 'fsw', 65e3), 1);
    this.msLast = Infinity; this.tAcc = 0; this.peak = 0; this.pOut = 0; this.warned = false; this.diags = [];
  }
  nd(k: number) { return this.n[this.pp[k]]; }
  /** the output target with the switching ripple (a triangle of ripple V p-p at fsw) when the max step resolves it */
  pvAt(t: number, ms: number): PsuP {
    const p = { ...this.pv };
    if (this.ripple > 0 && ms <= 0.1 / this.fsw && p.vout !== 0) {
      const x = t * this.fsw, ph = x - Math.trunc(x);
      const tri = 2 * Math.abs(2 * ph - 1) - 1;
      p.vout += 0.5 * this.ripple * tri * Math.sign(p.vout);
    }
    return p;
  }
  blockNodes() { return [this.nd(0), this.nd(1), this.acdc ? 0 : this.nd(2), this.acdc ? 0 : this.nd(3)]; }
  gAc() { const vrms = Math.max(this.peak / Math.SQRT2, 1); return this.pOut / (this.pv.eff * vrms * vrms) + 1e-9; }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    // the operating point is solved before the live max step is set (live.rs: Engine::new, op, then start_tran): no ripple there
    this.msLast = c.dc ? Infinity : c.ms ?? Infinity;
    const p = this.pvAt(c.t, this.msLast);
    if (this.acdc) { stG(c, this.nd(2), this.nd(3), this.gAc()); p.eff = 1e9; }
    const nd = this.blockNodes(), v = this.fv;
    for (let k = 0; k < 4; k++) v[k] = nv(c, nd[k]);
    fdStamp(c, nd, v, (x, i) => psuI(p, x, i));
    if (this.en >= 0) stG(c, this.n[this.en], this.nd(2), 1e-5);
  }
  accept(c: Ctx) {
    if (!this.ok) return;
    const h = c.t - (c.tp ?? c.t);
    this.tAcc = c.t;
    const vin = nv(c, this.nd(2)) - nv(c, this.nd(3)), okOld = this.pv.ok;
    const en = this.en < 0 || nv(c, this.n[this.en]) - nv(c, this.nd(1)) > 1;
    let ok: boolean;
    if (this.acdc) {
      // peak detector with 50 ms decay
      this.peak = c.dc ? Math.abs(vin) : Math.max(this.peak * Math.exp(-Math.max(h, 0) / 0.05), Math.abs(vin));
      ok = this.peak / Math.SQRT2 > this.vinMin;
    } else ok = vin > this.vinMin;
    this.pv.ok = ok && en ? 1 : 0;
    const vo = nv(c, this.nd(0)) - nv(c, this.nd(1)), io = (vo - this.pv.ok * this.pv.vout) / this.pv.rout, pNew = Math.max(-io * vo, 0);
    const ch = Math.abs(this.pv.ok - okOld) > 0.5 || (this.acdc && Math.abs(pNew - this.pOut) > 0.02 * Math.max(this.pOut, 0.01));
    this.pOut = pNew;
    if (!this.warned && !c.dc) {
      const vinIn = this.acdc ? this.peak / Math.SQRT2 : vin;
      if (vinIn > this.vinMax) { this.warned = true; this.diags.push(supplyWarnT(this.id, vinIn, this.vinMin, this.vinMax, c.t)); }
      else if (pNew > 1.1 * this.pout) { this.warned = true; this.diags.push(rating(this.id, 'output power', pNew, 'W', 'pout', this.pout, c.t)); }
    }
    if (ch) this.changed = true;
    this.pins(c);
  }
  maxStep() { return this.ok && this.acdc ? 1e-3 : Infinity; }
  pins(c: Ctx) {
    const out = this.n.map(() => 0), p = this.pvAt(this.tAcc, this.msLast);
    if (this.acdc) p.eff = 1e9;
    const v = [nv(c, this.nd(0)), nv(c, this.nd(1)), nv(c, this.nd(2)), nv(c, this.nd(3))], i = [0, 0, 0, 0];
    psuI(p, v, i);
    for (let k = 0; k < 4; k++) out[this.pp[k]] += this.acdc && k >= 2 ? 0 : i[k];
    if (this.acdc) { const ia = (nv(c, this.nd(2)) - nv(c, this.nd(3))) * this.gAc(); out[this.pp[2]] += ia; out[this.pp[3]] -= ia; }
    if (this.en >= 0) { const ie = (nv(c, this.n[this.en]) - nv(c, this.nd(2))) * 1e-5; out[this.en] += ie; out[this.pp[2]] -= ie; }
    this.pinI = out;
    this.vo = v[0] - v[1];
  }
  vo = 0;
  extra() { return this.ok ? { vout: this.vo } : null; }
  takeDiags() { const d = this.diags; this.diags = []; return d; }
  save() { return this.ok ? [this.peak, this.pv.ok, this.pOut, this.warned ? 1 : 0] : null; }
  restore(s: any) { if (this.ok && Array.isArray(s) && s.length >= 4) { this.peak = s[0]; this.pv.ok = s[1]; this.pOut = s[2]; this.warned = s[3] !== 0; } }
}

// ------------------------------------------------------------------ offline
interface OffP { ilim: number; vfb: number; rds: number; vreg: number }
/** power2.rs off_i: the currents into [D, S, FB, SUP, C] */
function offI(p: OffP, v: ArrayLike<number>, i: FdOut) {
  const vd = v[0], vs = v[1], vfbp = v[2], vsup = v[3], cc = v[4];
  const e = p.vfb - (vfbp - vs), w = 1e-5;
  const ic = smin2(smax2(2e-3 * e / 0.01 + cc, 0, w), 0.5 * p.ilim, w);
  const iSw = smin2(ic, smax2(vd - vs, 0, 1e-3) / p.rds, w);
  const isup = smax2((p.vreg - (vsup - vs)) / 1e3, 0, 1e-7) * sigmoid((vd - vsup - 1) / 0.2);
  i[0] = iSw + isup;
  i[1] = -iSw;
  i[2] = 1e-9 * (vfbp - vs);
  i[3] = -isup;
  i[1] -= i[2];
  i[4] = 0;
}
const OFF_TAU = 1e-3, OFF_K = 0.02;
class Offline extends P2 {
  pv: OffP = { ilim: 0.25, vfb: 1.65, rds: 24, vreg: 5.85 };
  q1 = 0; q2 = 0; c1 = 0; fv = [0, 0, 0, 0, 0];
  build() {
    const p = this.part;
    this.nInternal = 1;
    this.pv = { ilim: num(p, 'ilim', 0.25), vfb: num(p, 'vfb', 1.65), rds: num(p, 'rds_on', 24), vreg: p.variant === 'flyback' ? 10 : 5.85 };
  }
  get cn() { return this.internal[0] ?? 0; }
  nodes() { const n = this.n; return [n[0], n[1], n[2], n[3], this.cn]; }
  stampA(c: Ctx) {
    if (!this.ok) return;
    const r = row(this.cn), n = this.n;
    // integrator: tau dC/dt = 0.02 (vfb - V(FB)) (A per V s), a tiny leak
    at(c, r, r, 1e-9 + (c.dc ? 0 : ag0(c) * OFF_TAU));
    at(c, r, row(n[2]), OFF_K); at(c, r, row(n[1]), -OFF_K);
  }
  stampZ(c: Ctx) {
    if (!this.ok) return;
    c.z[row(this.cn)] += OFF_K * this.pv.vfb - (c.dc ? 0 : qhist(c, this.q1, this.q2, this.c1));
  }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    const p = this.pv, nd = this.nodes(), v = this.fv;
    for (let k = 0; k < 5; k++) v[k] = nv(c, nd[k]);
    fdStamp(c, nd, v, (x, i) => offI(p, x, i));
  }
  accept(c: Ctx) {
    if (!this.ok) return;
    const f = OFF_TAU * nv(c, this.cn);
    if (c.dc) { this.q1 = f; this.q2 = f; this.c1 = 0; }
    else { this.c1 = ag0(c) * f + qhist(c, this.q1, this.q2, this.c1); this.q2 = this.q1; this.q1 = f; }
    const v = this.nodes().map(k => nv(c, k)), i = [0, 0, 0, 0, 0];
    offI(this.pv, v, i);
    this.pinI = [i[0], i[1], i[2], i[3]];
    this.iSw = -i[1];
  }
  lte(c: Ctx, o: LteRec) {
    if (!this.ok) return;
    const f = OFF_TAU * nv(c, this.cn);
    recState(c, o, c.dc ? this.q1 : f, ag0(c) * f + qhist(c, this.q1, this.q2, this.c1));
  }
  iSw = 0;
  extra() { return this.ok ? { i_sw: this.iSw } : null; }
  save() { return null; }
  restore(_s: any) {}
}

export const DEVICES: Record<string, DevCtor> = { boostic: BoostIc, charger: Charger, batprot: Batprot, psu_module: PsuModule, offline: Offline };
export const DISCRETE = ['boostic', 'charger', 'batprot', 'psu_module'];
/** power2.rs dc_info: every pin in one group, the isolated and mains modules' two sides apart */
export function dcGroups(part: BscPart): number[][] | null {
  if (!(part.type in DEVICES)) return null;
  const n = part.pins.length;
  if (part.type === 'psu_module' && (part.variant === 'dcdc_iso' || part.variant === 'acdc')) return [[0, 1], [2, 3]];
  return [Array.from({ length: n }, (_, k) => k)];
}
