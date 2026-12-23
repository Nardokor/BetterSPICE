// gatedrv: the gate drivers of crates/bs-engine/src/devices/ext/ctrl.rs GateDrv, line for line. low: one output OUT between
// VDD and GND. high_boot: HO between VB and HS with a bootstrap diode VDD -> VB (is 1e-9, n 1.5). half_bridge: HO from HIN,
// LO from LIN, with the optional interlock (both inputs high: both outputs low), the dead time added to every turn-on
// and dt_min, the least time from the other output's turn-off to a turn-on; tpd_off is the turn-off delay.
// isolated: the 6-pin form on the high_boot roles (OUT between VDD2 and GND2, no bootstrap diode, GND2 tied to GND1 only
// by r_iso in parallel with c_iso), the 4-pin form is low. Outputs are ctrl.rs Out Norton drives (source 10 V / src_a, sink
// 10 V / snk_a, 5 ns edges) after tpd. UVLO on VDD (vdd_uvlo with vdd_hys) and on VB - HS (vb_uvlo, 0.3 V hysteresis) holds
// the outputs low. Inputs against GND with the hysteresis vhys about vth and a 1 MOhm pull-down; the input levels and the
// UVLO crossings are located as events. The supply draws iq from VDD and iq / 2 from VB.
import type { BscPart } from '../../types';
import { Dev, nv, stG, type Ctx, type LteRec, type ParamSpec } from '../devices';
import type { DevCtor } from './index';
import { num, CLed, Cap2 } from '../j1/common';
import { Out, hyst, supplyStamp, supplyI } from './bcommon';

const VARIANTS = ['low', 'high_boot', 'half_bridge', 'isolated'];
const P_LOW = ['IN', 'VDD', 'GND', 'OUT'];
const P_HB = ['IN', 'VDD', 'GND', 'HO', 'HS', 'VB'];
const P_HALF = ['HIN', 'LIN', 'VDD', 'GND', 'HO', 'HS', 'LO', 'VB'];

class GateDrv extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; perStep = true; rust = true;
  ok = true; gnd = 0; vdd = 0; ins: number[] = []; pulls: number[] = []; outs: [Out, number, boolean][] = [];
  vbhs: [number, number] | null = null; boot: CLed | null = null; bar: [number, number, number, number] | null = null; barC: Cap2 | null = null;
  lv: boolean[] = []; uv = false; uvb = false;
  vth = 1.65; vhys = 0.8; uvOn = 4.5; uvOff = 4.2; vbOn = 4.2; tpd = 20e-9; tpdOff = 20e-9; dt = 0; dtMin = 0; cmd: [boolean, number][] = []; interlock = false; iq = 1e-4; tAcc = 0;
  setup() {
    const p = this.part, v = p.variant ?? 'low', n = this.n;
    this.loadDiags = [];
    if (!VARIANTS.includes(v)) {
      this.loadDiags = [{ code: 'E_PARAM', message: `${this.id} (gatedrv) variant ${v} is unknown. Allowed values: ${VARIANTS.join(', ')}.`, fix: `Set ${this.id} variant to one of ${VARIANTS.join(', ')}.` }];
      this.ok = false; this.open = true; return;
    }
    const sixIso = v === 'isolated' && n.length === 6;
    // the isolated driver runs on the high_boot pin roles (6 pins) or the low ones (the older 4-pin form)
    const names = sixIso ? P_HB : v === 'isolated' ? P_LOW : v === 'high_boot' ? P_HB : v === 'half_bridge' ? P_HALF : P_LOW;
    if (n.length !== names.length) {
      this.loadDiags = [{ code: 'E_PARAM', message: `${this.id} (gatedrv ${v}) needs ${names.length} pins, has ${n.length}.`, fix: `Wire ${this.id} with pins ${names.join(', ')}.` }];
      this.ok = false; this.open = true; return;
    }
    this.ok = true;
    const i = (s: string) => names.indexOf(s);
    const gnd = i('GND'), vdd = i('VDD'), rs = 10 / num(p, 'src_a', 2), rk = 10 / num(p, 'snk_a', 3), tr = 5e-9;
    const out = (pin: number, h: number, l: number) => new Out(n[pin], n[h], n[l], pin, h, l, rs, rk, tr, Infinity);
    this.gnd = gnd; this.vdd = vdd; this.outs = []; this.ins = []; this.vbhs = null;
    if (names.length === 4) { this.ins.push(i('IN')); this.outs.push([out(i('OUT'), vdd, gnd), 0, false]); }
    else if (names.length === 6) { this.ins.push(i('IN')); this.outs.push([out(i('HO'), i('VB'), i('HS')), 0, true]); this.vbhs = [i('VB'), i('HS')]; }
    else {
      this.ins.push(i('HIN'), i('LIN'));
      this.outs.push([out(i('HO'), i('VB'), i('HS')), 0, true], [out(i('LO'), vdd, gnd), 1, false]);
      this.vbhs = [i('VB'), i('HS')];
    }
    this.pulls = this.ins.slice();
    // bootstrap diode VDD -> VB (an exponential junction, about 0.8 V at 1 A)
    this.boot = this.vbhs && !sixIso && num(p, 'boot_diode', 1) > 0.5 ? new CLed(n[vdd], n[this.vbhs[0]], 1e-9, 1.5) : null;
    const uvOn = num(p, 'vdd_uvlo', 4.5);
    this.lv = this.ins.map(() => false); this.uv = false; this.uvb = false;
    this.vth = num(p, 'vth', 1.65); this.vhys = num(p, 'vhys', 0.8); this.uvOn = uvOn; this.uvOff = uvOn - num(p, 'vdd_hys', 0.3);
    this.vbOn = num(p, 'vb_uvlo', 4.2); this.tpd = num(p, 'tpd', 20e-9); this.dt = num(p, 'deadtime', 0);
    this.tpdOff = num(p, 'tpd_off', this.tpd); this.dtMin = num(p, 'dt_min', 0); this.cmd = [[false, -Infinity], [false, -Infinity]];
    this.interlock = num(p, 'interlock', 0) > 0.5; this.iq = num(p, 'iq', 0.1e-3); this.tAcc = 0;
    // the barrier of the 6-pin isolated form, datasheet class of isolated gate drivers (UCC5350, Si823x, ADuM4135): R_IO
    // above 1e12 ohm, C_IO about 1 pF
    this.bar = sixIso ? [gnd, i('HS'), Math.max(num(p, 'r_iso', 1e12), 1e-3), Math.max(num(p, 'c_iso', 1e-12), 0)] : null;
    this.barC = this.bar && this.bar[3] > 0 ? new Cap2(n[this.bar[0]], n[this.bar[1]]) : null;
  }
  v(c: Ctx, a: number, b: number) { return nv(c, this.n[a]) - nv(c, this.n[b]); }
  read(c: Ctx): [boolean[], boolean, boolean] {
    const lv = this.ins.map((k, j) => hyst(this.v(c, k, this.gnd), this.vth, this.vhys, this.lv[j]));
    const vd = this.v(c, this.vdd, this.gnd), uv = this.uv ? vd > this.uvOff : vd > this.uvOn;
    let uvb = true;
    if (this.vbhs) { const x = this.v(c, this.vbhs[0], this.vbhs[1]); uvb = this.uvb ? x > this.vbOn - 0.3 : x > this.vbOn; }
    return [lv, uv, uvb];
  }
  stampA(c: Ctx) {
    if (!this.ok) return;
    for (const [o] of this.outs) o.stamp(c);
    for (const k of this.pulls) stG(c, this.n[k], this.n[this.gnd], 1e-6);
    if (this.bar) { stG(c, this.n[this.bar[0]], this.n[this.bar[1]], 1 / this.bar[2]); if (this.barC) this.barC.stampA(c, this.bar[3]); }
  }
  stampZ(c: Ctx) { if (this.ok && this.barC) this.barC.stampZ(c, this.bar![3]); }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    if (this.boot) this.boot.stamp(c);
    supplyStamp(c, this.n[this.vdd], this.n[this.gnd], this.iq);
    if (this.vbhs) supplyStamp(c, this.n[this.vbhs[0]], this.n[this.vbhs[1]], 0.5 * this.iq);
  }
  limitLoad(c: Ctx, _pred: boolean) { return this.ok && this.boot ? this.boot.limit(c) : false; }
  converged(c: Ctx) { return !this.boot || this.boot.converged(c); }
  event(c: Ctx) {
    if (!this.ok || c.dc) return false;
    const [lv, uv, uvb] = this.read(c);
    return lv.some((x, k) => x !== this.lv[k]) || uv !== this.uv || uvb !== this.uvb;
  }
  accept(c: Ctx) {
    if (!this.ok) return;
    this.tAcc = c.t;
    if (this.barC) this.barC.accept(c, this.bar![3]);
    const [lv, uv, uvb] = this.read(c), dc = !!c.dc;
    const changed = lv.some((x, k) => x !== this.lv[k]) || uv !== this.uv || uvb !== this.uvb;
    if (changed || dc) {
      this.lv = lv; this.uv = uv; this.uvb = uvb;
      const both = this.lv.length === 2 && this.lv[0] && this.lv[1];
      let ch = false;
      const on = this.outs.map(([, k, high], j) => {
        const x = this.lv[k] && this.uv && (!high || this.uvb) && !(this.interlock && both);
        if (!x && this.cmd[j][0] && !dc) this.cmd[j][1] = c.t + this.tpdOff;
        this.cmd[j][0] = x;
        return x;
      });
      this.outs.forEach(([o], j) => {
        const delay = on[j] ? Math.max(this.tpd + this.dt, this.cmd[1 - j][1] + this.dtMin - c.t) : this.tpdOff;
        if (o.set(c.t, on[j], delay, dc)) ch = true;
      });
      if (ch || (dc && changed)) this.changed = true;
    }
    this.pins(c);
  }
  lte(c: Ctx, o: LteRec) { if (this.ok && this.barC) this.barC.rec(c, o, this.bar![3]); }
  nextBreakpoint(t: number) { let b = Infinity; for (const [o] of this.outs) b = Math.min(b, o.e.nextBreakpoint(t)); return b; }
  pins(c: Ctx) {
    const out = this.n.map(() => 0);
    for (const [o] of this.outs) o.currents(c, this.tAcc, out);
    for (const k of this.pulls) { const i = this.v(c, k, this.gnd) * 1e-6; out[k] += i; out[this.gnd] -= i; }
    if (this.bar) { const [a, b, r] = this.bar, i = this.v(c, a, b) / r + (this.barC ? this.barC.current() : 0); out[a] += i; out[b] -= i; }
    if (this.boot && this.vbhs) { const i = this.boot.current(c); out[this.vdd] += i; out[this.vbhs[0]] -= i; }
    const iq = supplyI(c, this.n[this.vdd], this.n[this.gnd], this.iq);
    out[this.vdd] += iq; out[this.gnd] -= iq;
    if (this.vbhs) { const [vb, hs] = this.vbhs, i = supplyI(c, this.n[vb], this.n[hs], 0.5 * this.iq); out[vb] += i; out[hs] -= i; }
    this.pinI = out;
  }
  /** a turned-down step goes back to the bootstrap diode's load point before it (the outputs change only at accept) */
  snap() { return this.boot ? this.boot.vd : 0; }
  unsnap(s: any) { if (this.boot) this.boot.vd = s; }
  extra(): Record<string, number> | null {
    if (!this.ok) return null;
    const o: Record<string, number> = {};
    this.outs.forEach(([x], k) => { o[`out${k + 1}`] = x.e.value(this.tAcc); });
    o.uvlo_ok = +(this.uv && this.uvb);
    // the duty and period of each output, under its symbol pin's name (OUT; HO on high_boot; HO and LO on half_bridge; OUT
    // on the isolated driver, which runs on the high_boot roles): ctrl.rs readouts
    const pins = this.outs.length === 2 ? ['HO', 'LO'] : this.outs[0][2] && !this.bar ? ['HO'] : ['OUT'];
    this.outs.forEach(([x], k) => x.duty.put(this.tAcc, pins[k], o));
    return o;
  }
}

export const DEVICES: Record<string, DevCtor> = { gatedrv: GateDrv };
export const DISCRETE = ['gatedrv'];
/** ctrl.rs dc_info: every pin tied to the ground pin through the model */
export function dcGroups(part: BscPart): number[][] | null {
  return part.type === 'gatedrv' ? [Array.from({ length: part.pins.length }, (_, i) => i)] : null;
}
