// hsctl: the controllers of an external N-channel FET in a power path, crates/bs-engine/src/devices/ext/hsctl.rs line for
// line. One 11-pin list, VIN GND GATE SENSE OUT EN TIMER PGD FB OVLO PWR (PWR is not used). hotswap: the gate current ig_on
// up to vg_max above OUT, the current-limit amplifier (k_cl above vcl on VIN - SENSE), the gate sinks ig_off and ig_flt, the
// fault timer (it_chg / it_norm / it_dis, trip v_timer, release v_timer_rst with retry), the power-good output (from FB or
// from SENSE - OUT) and the SENSE bias. ideal_diode: SENSE is the anode, EN the OFF input, the forward-drop loop (v_fwd,
// k_fb, i_fb_max), the reverse comparator v_rev and the forward-drop flag v_fgd on PGD. The discrete state (run, rev, fault,
// pgd, src) changes in accept, its crossings are located as events. The gate's voltage above its reference moves by at most
// 20 mV per iteration (FdLim).
import type { BscPart } from '../../types';
import { Dev, JFdLim, nv, fdStamp, sigmoid, smax2, type Ctx, type FdOut, type ParamSpec } from '../devices';
import type { DevCtor } from './index';
import { num } from '../j1/common';
import { variantErr } from './common-b';

const VARIANTS = ['hotswap', 'ideal_diode'];
const PINS = ['VIN', 'GND', 'GATE', 'SENSE', 'OUT', 'EN', 'TIMER', 'PGD', 'FB', 'OVLO', 'PWR'];
const VIN = 0, GND = 1, GATE = 2, SENSE = 3, OUT = 4, EN = 5, TIMER = 6, PGD = 7, FB = 8, OVLO = 9;

/** hsctl.rs spos: zero at and below zero, x well above, a soft corner of width w */
const spos = (x: number, w: number) => (x <= 0 ? 0 : x * sigmoid(x / w));

interface HsP {
  igOn: number; igOff: number; igFlt: number; rOff: number; vgMax: number; vcl: number; kCl: number; iq: number; iqOff: number; vEn: number; vEnHys: number;
  vOvlo: number; vPor: number; vRev: number; vRevHys: number; vFwd: number; kFb: number; iFbMax: number; vPgd: number; vFgd: number; vFgdHys: number;
  itChg: number; itNorm: number; itDis: number; vTimer: number; vTimerRst: number; iSense: number; rPgdOn: number; rPgdOff: number;
  pgdSrc: number; pgdLow: boolean; retry: boolean; timerSrc: number;
}
interface St { run: boolean; rev: boolean; fault: boolean; pgd: boolean; src: boolean }
const ST0: St = { run: false, rev: false, fault: false, pgd: false, src: false };
const same = (a: St, b: St) => a.run === b.run && a.rev === b.rev && a.fault === b.fault && a.pgd === b.pgd && a.src === b.src;

/** hsctl.rs HsCtl::build: the parameters with the variant's defaults */
function hsP(p: BscPart, hot: boolean): HsP {
  const n = (k: string, d: number) => num(p, k, d), sel = (k: string) => Math.min(Math.max(Math.round(n(k, 0)), 0), 2);
  return {
    igOn: n('ig_on', hot ? 20e-6 : 32e-6), igOff: n('ig_off', hot ? 2e-3 : 1), igFlt: n('ig_flt', hot ? 80e-3 : 1), rOff: n('r_off', hot ? 1 : 1.5),
    vgMax: n('vg_max', hot ? 12 : 18), vcl: n('vcl', 0), kCl: Math.max(n('k_cl', hot ? 0.05 : 0), 1e-9), iq: n('iq', hot ? 1e-3 : 100e-6), iqOff: n('iq_off', 0),
    vEn: n('v_en', hot ? 1.2 : 1.47), vEnHys: n('v_en_hys', hot ? 0.1 : 0.16), vOvlo: n('v_ovlo', 0), vPor: n('v_por', 0), vRev: n('v_rev', 0.027),
    vRevHys: n('v_rev_hys', 0.01), vFwd: n('v_fwd', 0.02), kFb: Math.max(n('k_fb', 0.05), 1e-9), iFbMax: n('i_fb_max', 50e-6), vPgd: n('v_pgd', 0),
    vFgd: n('v_fgd', 0), vFgdHys: n('v_fgd_hys', 0.095), itChg: n('it_chg', 0), itNorm: n('it_norm', 0), itDis: n('it_dis', 6e-3), vTimer: n('v_timer', 2),
    vTimerRst: n('v_timer_rst', 0.3), iSense: n('i_sense', 0), rPgdOn: Math.max(n('r_pgd_on', 7.5), 1e-3), rPgdOff: Math.max(n('r_pgd_off', 100e6), 1),
    pgdSrc: sel('pgd_src'), pgdLow: n('pgd_low', 0) >= 0.5, retry: n('retry', 0) >= 0.5, timerSrc: sel('timer_src'),
  };
}

/** hsctl.rs currents: the currents into the block at its pins for pin voltages v, with the discrete state st */
function currents(hot: boolean, p: HsP, v: ArrayLike<number>, st: St, i: FdOut) {
  const g0 = v[GND], vin = v[VIN] - g0, vg = v[GATE] - g0, vs = v[SENSE] - g0, vout = v[OUT] - g0;
  /** a current x from pin a to pin b */
  const flow = (a: number, b: number, x: number) => { i[a] += x; i[b] -= x; };
  const up = Math.tanh(Math.max(vin, vs, vout) / 0.3);
  flow(VIN, GND, (st.run ? p.iq : p.iqOff) * up);
  if (hot) {
    const vt = v[TIMER] - g0;
    // the gate's DC path to the source
    flow(GATE, OUT, (vg - vout) / 1e8);
    if (st.run && !st.fault) {
      flow(GND, GATE, p.igOn * up);
      flow(GATE, OUT, 0.5 * spos(vg - (vout + p.vgMax), 0.01));
      if (p.vcl > 0) flow(GATE, GND, p.kCl * spos(vin - vs - p.vcl, 0.0005));
    } else {
      const isink = st.fault ? p.igFlt : p.igOff;
      flow(GATE, GND, isink * Math.tanh((smax2(vg, 0, 0.002) - 0.001) / (p.rOff * Math.max(isink, 1e-12))));
    }
    if (p.iSense > 0) flow(SENSE, GND, p.iSense);
    // the gate-to-ground diode
    flow(GND, GATE, 0.5 * spos(-0.1 - vg, 0.01));
    const ic = st.run && !st.fault ? (st.src ? p.itChg : p.itNorm) : 0;
    if (ic > 0) flow(GND, TIMER, ic);
    else flow(TIMER, GND, p.itDis * Math.tanh((smax2(vt, 0, 0.005) - 0.0025) / Math.max(p.itDis, 1e-12)));
    flow(TIMER, GND, vt / 1e8);
    if (p.vTimer > 0) flow(TIMER, GND, 0.5 * spos(vt - (p.vTimer + 0.5), 0.05));
    flow(PGD, GND, (v[PGD] - g0) / (st.pgd ? p.rPgdOn : p.rPgdOff));
  } else {
    flow(GATE, SENSE, (vg - vs) / 1e8);
    if (st.run && !st.rev) {
      flow(SENSE, GATE, p.igOn * up);
      flow(GATE, SENSE, 0.5 * spos(vg - (vs + p.vgMax), 0.01));
      flow(GATE, SENSE, p.iFbMax * Math.tanh(p.kFb * spos(p.vFwd - (vs - vout), 0.002) / Math.max(p.iFbMax, 1e-12)));
    } else flow(GATE, SENSE, p.igOff * Math.tanh((smax2(vg - vs, 0, 0.002) - 0.001) / (p.rOff * Math.max(p.igOff, 1e-12))));
    // the gate cannot be driven below the source
    flow(SENSE, GATE, 0.5 * spos(vs - 0.6 - vg, 0.01));
    if (p.vFgd > 0) flow(PGD, GND, (v[PGD] - g0) / (st.pgd ? p.rPgdOn : p.rPgdOff));
  }
}

class HsCtl extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  ok = true; built = false; hot = true;
  pp: HsP = hsP({ id: '', type: 'hsctl', pins: [], p: {} } as unknown as BscPart, true);
  st: St = { ...ST0 };
  fd = new JFdLim([[GATE, OUT]], 0.02); fdV: number[] = new Array(PINS.length).fill(0); fdFresh = false;
  setup() {
    const p = this.part, v = p.variant ?? 'hotswap', prev = this.built ? this.save() : null;
    const known = VARIANTS.includes(v);
    this.ok = known && this.n.length === PINS.length;
    this.loadDiags = this.ok ? [] : [{ severity: 'error', ...(known
      ? { code: 'E_PARAM', message: `${this.id} (hsctl) needs ${PINS.length} pins, has ${this.n.length}.`, fix: `Wire ${this.id} with pins ${PINS.join(', ')}.` }
      : variantErr(this.id, 'hsctl', v, VARIANTS)) }];
    if (!this.ok) { this.open = true; return; }
    this.hot = v === 'hotswap';
    this.pp = hsP(p, this.hot);
    this.fd = new JFdLim([[GATE, this.hot ? OUT : SENSE]], 0.02);
    this.st = { ...ST0 };
    if (prev) this.restore(prev);
    this.built = true;
  }
  /** hsctl.rs next_state: the state the circuit asks for at the solution, with the hysteresis of the present one */
  next(c: Ctx): St {
    const p = this.pp, st = this.st, g0 = nv(c, this.n[GND]), v = (k: number) => nv(c, this.n[k]) - g0;
    const por = p.vPor <= 0 || (st.run ? v(VIN) > 0.9 * p.vPor : v(VIN) > p.vPor);
    const o: St = { ...ST0 };
    if (this.hot) {
      o.run = v(EN) > (st.run ? p.vEn - p.vEnHys : p.vEn) && !(p.vOvlo > 0 && v(OVLO) > p.vOvlo) && por;
      const vds = v(SENSE) - v(OUT);
      o.src = p.timerSrc === 0 ? p.vcl > 0 && v(VIN) - v(SENSE) > p.vcl : p.timerSrc === 1 && vds > 0;
      o.fault = st.fault ? (p.retry ? v(TIMER) > p.vTimerRst : o.run) : o.run && o.src && p.itChg > 0 && v(TIMER) > p.vTimer;
      const good = o.run && !o.fault && (p.pgdSrc === 0 ? v(FB) > p.vPgd : p.pgdSrc === 1 ? vds < p.vPgd : true);
      o.pgd = p.pgdSrc !== 2 && good === p.pgdLow;
    } else {
      o.run = !(v(EN) > (st.run ? p.vEn : p.vEn - p.vEnHys)) && por;
      const drop = v(SENSE) - v(OUT);
      o.rev = -drop > (st.rev ? p.vRev - p.vRevHys : p.vRev);
      if (p.vFgd > 0) o.pgd = !o.run && drop > (st.pgd ? p.vFgd - p.vFgdHys : p.vFgd);
    }
    return o;
  }
  /** common.rs FdLim: the linearisation point, the gate limited */
  fdPoint(c: Ctx) {
    const v = this.fdV;
    for (let k = 0; k < v.length; k++) v[k] = nv(c, this.n[k]);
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
    if (!this.fdFresh) this.fdPoint(c);
    this.fdFresh = false;
    const { hot, pp, st } = this;
    // hsctl.rs setup: FdLim::fine, the 1e-9 V difference step
    fdStamp(c, this.n, this.fdV, (v, i) => currents(hot, pp, v, st, i), 1e-9);
  }
  event(c: Ctx) { return this.ok && !c.dc && !same(this.next(c), this.st); }
  accept(c: Ctx) {
    if (!this.ok) return;
    const s = this.next(c);
    if (!same(s, this.st)) { this.st = s; this.changed = true; }
    const out = this.n.map(() => 0);
    currents(this.hot, this.pp, this.n.map(k => nv(c, k)), this.st, out);
    this.pinI = out;
  }
  /** hsctl.rs save: a topology edit keeps the fault latch and the comparators */
  save() { const s = this.st; return this.ok ? [+s.run, +s.rev, +s.fault, +s.pgd, +s.src] : null; }
  restore(s: any) {
    if (!this.ok || !Array.isArray(s) || s.length < 5) return;
    this.st = { run: s[0] !== 0, rev: s[1] !== 0, fault: s[2] !== 0, pgd: s[3] !== 0, src: s[4] !== 0 };
  }
  extra(): Record<string, number> | null {
    const s = this.st;
    return this.ok ? { on: s.run && !s.fault && !s.rev ? 1 : 0, fault: +s.fault, pgd: +s.pgd } : null;
  }
}

export const DEVICES: Record<string, DevCtor> = { hsctl: HsCtl };
export const DISCRETE = ['hsctl'];
/** hsctl.rs dc_info: every pin but the open-drain PGD in one group */
export function dcGroups(part: BscPart): number[][] | null {
  return part.type === 'hsctl' ? [Array.from({ length: part.pins.length }, (_, k) => k).filter(k => k !== PGD)] : null;
}
