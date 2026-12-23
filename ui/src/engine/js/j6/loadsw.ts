// loadsw: the load switch IC, crates/bs-engine/src/devices/ext/power.rs LoadSw line for line (variants loadsw: VIN VOUT ON
// GND, efuse: VIN VOUT EN ILIM GND, ideal_diode: IN OUT CE GND, hiside: IN OUT ON GND). The pass element is a block
// (FdBlock): while it turns on the output follows s V(IN) (s the smoothstep edge over t_rise, linear for the efuse, a voltage ramp through
// gon = 1 / ron), then it is ron, with no reverse current and a 1 nS leak. The efuse holds ILIM at 1 V through 1 kOhm and
// limits the current to k_ilim / R(ILIM), and after t_flt in the limit it trips off until ON is taken low. The ideal diode
// conducts only forward (V(IN) > V(OUT) + 20 mV, a sigmoid of 5 mV). ON above von (relative to GND) is located as an event;
// the quick output discharge (qod, not on the ideal diode) is 100 ohm from VOUT to GND while off. The plain switch
// limits its current at ilim when the part sets it (an absent ilim is no limit). The enable is a comparator with
// hysteresis von_hys (on above von, off below von - von_hys); en_low = 1 inverts it (on below von, off above von + von_hys).
// von_ref = 1 measures ON against VIN instead of GND: a gate input that stands above the supply rail (high-side switch).
import type { BscPart } from '../../types';
import { Dev, Edge, nv, stG, fdStamp, sigmoid, smin2, smax2, type Ctx, type FdOut, type ParamSpec } from '../devices';
import type { DevCtor } from './index';
import { num } from '../j1/common';

const VARIANTS = ['loadsw', 'efuse', 'ideal_diode', 'hiside'];
const PINS: Record<string, string[]> = {
  loadsw: ['VIN', 'VOUT', 'ON', 'GND'], efuse: ['VIN', 'VOUT', 'EN', 'ILIM', 'GND'], ideal_diode: ['IN', 'OUT', 'CE', 'GND'], hiside: ['IN', 'OUT', 'ON', 'GND'],
};
const enum K { Plain, Efuse, Ideal }
interface LswP { kind: K; gon: number; kIlim: number; ilim: number }

/** power.rs lsw_limit: the current limit of an eFuse from the ILIM pin voltage */
const lswLimit = (p: LswP, vr: number) => p.kIlim * smax2(1 - vr, 0, 1e-4) / (1e3 * smax2(vr, 1e-3, 1e-4));

/** power.rs lsw_pass: the current of the pass element before any limit */
function lswPass(p: LswP, s: number, vin: number, vout: number) {
  const w0 = 1e-4;
  return smax2(p.gon * (s * vin - vout), 0, w0) - smax2(0, 0, w0) + 1e-9 * (vin - vout);
}

/** power.rs lsw_i: the currents into [VIN, VOUT, ILIM] at turn-on fraction s */
function lswI(p: LswP, s: number, v: ArrayLike<number>, i: FdOut) {
  const vin = v[0], vout = v[1], vil = v[2];
  let ip = lswPass(p, s, vin, vout);
  if (p.kind === K.Efuse) {
    i[2] = (vil - 1) / 1e3;
    const lim = lswLimit(p, vil);
    const w = 1e-3 * Math.max(lim, 1e-6);
    ip = smin2(ip, lim, w);
  } else if (p.kind === K.Ideal) {
    ip *= sigmoid((vin - vout - 0.02) / 0.005);
    i[2] = 0;
  } else {
    i[2] = 0;
    // a plain switch with an internal current limit (ilim > 0)
    if (p.ilim > 0) ip = smin2(ip, p.ilim, 1e-3 * Math.max(p.ilim, 1e-6));
  }
  i[0] = ip;
  i[1] = -ip;
}

class LoadSw extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  ok = true; built = false;
  pv: LswP = { kind: K.Plain, gon: 1 / 0.03, kIlim: 1e5, ilim: 2 };
  /** block pins VIN, VOUT, ILIM (-1 none), the control and GND pins */
  bp = [0, 1, -1]; ctl = 2; gnd = 3;
  edge = new Edge(0, 1e-3); von = 1; vonHys = 0; enLow = false; vonRef = false; qod = true; tAcc = 0; on = false; inLimitSince: number | null = null; tFlt = 1e-3; tripped = false;
  fv = [0, 0, 0];
  /** power.rs LoadSw: s V(IN) - V(OUT) at the last point, and the ramp value of the last load */
  drop = 0; sLoad = 0;
  setup() {
    const p = this.part, v = p.variant ?? 'loadsw';
    this.ok = VARIANTS.includes(v) && this.n.length === PINS[v].length;
    if (!this.ok) {
      this.loadDiags = [{ code: 'E_MODEL', message: `The JS live engine has no model for loadsw variant ${v} with ${this.n.length} pins (${this.id}), so it is left open.`, fix: 'Use the WASM engine or Simulate for this part type.', severity: 'warning' }];
      this.open = true; return;
    }
    // a value set on a built part rebuilds it with its state (live.rs set_param: LoadSw has no update)
    const prev = this.built ? this.save() : null;
    const names = PINS[v], ix = (s: string) => names.indexOf(s);
    const kind = v === 'efuse' ? K.Efuse : v === 'ideal_diode' ? K.Ideal : K.Plain;
    this.pv = { kind, gon: 1 / num(p, 'ron', 0.03), kIlim: num(p, 'k_ilim', 1e5), ilim: p.p != null && 'ilim' in p.p ? num(p, 'ilim', 2) : 0 };
    const vin = ix('VIN') >= 0 ? ix('VIN') : ix('IN'), vout = ix('VOUT') >= 0 ? ix('VOUT') : ix('OUT');
    this.bp = [vin, vout, ix('ILIM')];
    this.ctl = ix('ON') >= 0 ? ix('ON') : ix('EN') >= 0 ? ix('EN') : ix('CE');
    this.gnd = ix('GND');
    this.edge = new Edge(0, num(p, 't_rise', 1e-3));
    this.von = num(p, 'von', 1);
    this.vonHys = num(p, 'von_hys', 0);
    this.enLow = num(p, 'en_low', 0) >= 0.5;
    this.vonRef = num(p, 'von_ref', 0) >= 0.5;
    this.qod = num(p, 'qod', 1) >= 0.5 && kind !== K.Ideal;
    this.tAcc = 0; this.on = false; this.inLimitSince = null; this.tFlt = num(p, 't_flt', 1e-3); this.tripped = false;
    if (prev) this.restore(prev);
    this.built = true;
  }
  node(k: number) { return k < 0 ? 0 : this.n[k]; }
  nodes() { return [this.node(this.bp[0]), this.node(this.bp[1]), this.node(this.bp[2])]; }
  /** power.rs LoadSw::on_level: von is the turn-on threshold, von_hys the hysteresis width; en_low inverts the input;
   * von_ref = 1 measures ON against VIN instead of GND (a gate input that stands above the supply rail) */
  onLevel(c: Ctx) {
    const ve = nv(c, this.n[this.ctl]) - (this.vonRef ? nv(c, this.n[this.bp[0]]) : nv(c, this.n[this.gnd]));
    if (this.enLow) return this.on ? ve < this.von + this.vonHys : ve < this.von;
    return this.on ? ve > this.von - this.vonHys : ve > this.von;
  }
  /** power.rs LoadSw::ramp: an eFuse ramps its output linearly over t_rise (constant dV/dt), the others by the smoothstep edge */
  ramp(t: number) {
    const e = this.edge;
    if (this.pv.kind !== K.Efuse || t <= e.t0 || t >= e.t0 + e.tr) return e.value(t);
    return e.from + (e.target - e.from) * (t - e.t0) / e.tr;
  }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    const s = this.ramp(c.t), p = this.pv, nd = this.nodes(), v = this.fv;
    for (let k = 0; k < 3; k++) v[k] = nv(c, nd[k]);
    // the first load of a new point on the ramp starts at the drop of the last point (power.rs load, FdLim::load_from)
    if (!c.dc && s !== this.sLoad && s > 0 && s < 1 && this.drop > 0) v[1] = s * v[0] - this.drop;
    this.sLoad = s;
    // a fine step: the pass element turns on within w0 / gon (0.2 uV at 2 mOhm), well under the default 1 uV step
    fdStamp(c, nd, v, (x, i) => lswI(p, s, x, i), 1e-9);
    // quick output discharge 100 ohm while off
    if (this.qod) stG(c, this.n[this.bp[1]], this.n[this.gnd], (1 - s) / 100 + 1e-12);
  }
  event(c: Ctx) { return this.ok && !c.dc && this.onLevel(c) !== this.on; }
  accept(c: Ctx) {
    if (!this.ok) return;
    this.tAcc = c.t;
    this.drop = this.ramp(c.t) * nv(c, this.n[this.bp[0]]) - nv(c, this.n[this.bp[1]]);
    const lv = this.onLevel(c);
    let ch = false;
    if (lv !== this.on) {
      this.on = lv;
      if (!lv) this.tripped = false;
      ch = true;
    }
    // efuse thermal shutdown after t_flt in current limit
    if (this.pv.kind === K.Efuse && this.on && !this.tripped) {
      const s = this.ramp(c.t), nd = this.nodes(), v = nd.map(k => nv(c, k));
      const limiting = 0.95 * lswPass(this.pv, s, v[0], v[1]) > lswLimit(this.pv, v[2]) && s > 0.99;
      if (limiting && this.inLimitSince === null) this.inLimitSince = c.t;
      else if (limiting && c.t - this.inLimitSince! > this.tFlt) { this.tripped = true; ch = true; }
      else if (!limiting) this.inLimitSince = null;
    }
    const want = this.on && !this.tripped ? 1 : 0;
    if (this.edge.target !== want) {
      if (c.dc) { this.edge = new Edge(want, this.edge.tr); this.edge.t0 = -1; } else { const now = this.ramp(c.t); this.edge.go(c.t, want); this.edge.from = now; }
      ch = true;
    }
    if (ch) this.changed = true;
    this.pins(c);
  }
  pins(c: Ctx) {
    const out = this.n.map(() => 0), s = this.ramp(this.tAcc), nd = this.nodes(), v = nd.map(k => nv(c, k)), i = [0, 0, 0];
    lswI(this.pv, s, v, i);
    out[this.bp[0]] += i[0]; out[this.bp[1]] += i[1];
    if (this.bp[2] >= 0) out[this.bp[2]] += i[2];
    if (this.qod) {
      const iq = (nv(c, this.n[this.bp[1]]) - nv(c, this.n[this.gnd])) * ((1 - s) / 100 + 1e-12);
      out[this.bp[1]] += iq; out[this.gnd] -= iq;
    }
    this.pinI = out;
  }
  nextBreakpoint(t: number) { return this.ok ? this.edge.nextBreakpoint(t) : Infinity; }
  /** power.rs save: an eFuse that tripped stays off across a topology edit */
  save() { return this.ok ? [this.on ? 1 : 0, this.tripped ? 1 : 0, this.inLimitSince ?? -1, this.edge.from, this.edge.target, this.edge.t0] : null; }
  restore(s: any) {
    if (!this.ok || !Array.isArray(s) || s.length < 6) return;
    this.on = s[0] !== 0; this.tripped = s[1] !== 0; this.inLimitSince = s[2] >= 0 ? s[2] : null;
    const e = new Edge(0, this.edge.tr); e.from = s[3]; e.target = s[4]; e.t0 = s[5]; this.edge = e;
  }
  extra() { return this.ok ? { on: this.edge.target, fault: this.tripped ? 1 : 0 } : null; }
}

export const DEVICES: Record<string, DevCtor> = { loadsw: LoadSw };
export const DISCRETE = ['loadsw'];
/** power.rs dc_info: every pin in one group (no PG, NC or BST on a load switch) */
export function dcGroups(part: BscPart): number[][] | null {
  if (part.type !== 'loadsw') return null;
  const names = PINS[part.variant ?? 'loadsw'] ?? PINS.loadsw, n = Math.min(part.pins.length, names.length);
  return [Array.from({ length: n }, (_, k) => k)];
}
