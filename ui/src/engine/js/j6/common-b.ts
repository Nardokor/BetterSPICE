// The shared pieces of J6 group B (scr, triac, diac, gdt, ssr, opto, lamp), line for line from
// crates/bs-engine/src/devices/ext/ssr.rs: the triac output core (Triac) and the LED command logic with hysteresis and
// delays (LedCmd).
import { nv, stG, stI, Edge, sigmoid, softplus, VT, type Ctx } from '../devices';
import { CLed } from '../j1/common';

/** The solution of an accepted step: `xs` is the x of the part's stamp context, the engine's iterate array, which holds the
 *  solution once the step is accepted (JsEngine hands accept and lte the solution too, and the parts that own states load
 *  once more there, as engine.rs load_states_at_solution does). Rust gives pin currents and readouts at the solution. */
export const solCtx = (c: Ctx, xs: Float64Array | null): Ctx => (xs && xs !== c.x && xs.length === c.x.length ? { ...c, x: xs } : c);
/** common.rs T_EDGE: the on / off blend of a contact or a triac moves over this time */
export const T_EDGE = 1e-6;
/** common.rs Led::new: a junction a -> k whose saturation current gives vf at iref (emission n) */
export const led = (a: number, k: number, vf: number, iref: number, n: number) => new CLed(a, k, iref / Math.exp(vf / (n * VT)), n);
/** the E_PARAM of an unknown variant (common.rs variant_err) */
export function variantErr(id: string, kind: string, v: string | undefined, allowed: string[]) {
  return { code: 'E_PARAM', message: `${id} (${kind}) variant ${v ?? ''} is unknown. Allowed values: ${allowed.join(', ')}.`, fix: `Set ${id} variant to one of ${allowed.join(', ')}.` };
}

const W0 = 0.02;
/** ssr.rs srelu: the smooth relu of corner W0 and its slope */
const srelu = (x: number): [number, number] => [W0 * softplus(x / W0), sigmoid(x / W0)];

/** ssr.rs Triac: a bidirectional thyristor output between nodes a (MT2) and b (MT1), i = v / roff + w(s) f(v) with
 *  f(v) = (sp(v - vtm) - sp(-v - vtm)) / ron and w(s) = (ron / roff)^(1 - s), the on / off blend s an Edge over T_EDGE.
 *  Fires on its command (only while |v| < vzc when it has a zero-cross window), holds until |i| < ih and the command is off. */
export class Triac {
  edge = new Edge(0, T_EDGE);
  unidirectional = false;
  lratio: number;
  tAcc = 0;
  /** holding current of the direction b -> a */
  ihNeg: number;
  constructor(public a: number, public b: number, public ron: number, public roff: number, public vtm: number, public ih: number, public vzc: number | null) {
    this.lratio = Math.log(ron / roff);
    this.ihNeg = ih;
  }
  belowHolding(i: number) { return Math.abs(i) < (i < 0 ? this.ihNeg : this.ih); }
  iv(v: number, t: number): [number, number] {
    const s = this.edge.value(t), w = Math.exp((1 - s) * this.lratio);
    const [p, dp] = srelu(v - this.vtm);
    const [n, dn] = this.unidirectional ? [0, 0] : srelu(-v - this.vtm);
    const f = (p - n) / this.ron, df = (dp + dn) / this.ron;
    return [v / this.roff + w * f, 1 / this.roff + w * df];
  }
  v(c: Ctx) { return nv(c, this.a) - nv(c, this.b); }
  /** Triac::load: linearised at the iterate, the blend at the step's time */
  stamp(c: Ctx) { const v = this.v(c), [i, g] = this.iv(v, c.t); stG(c, this.a, this.b, g); stI(c, this.a, this.b, i - g * v); }
  /** the current a -> b at the solution, the blend at the last accepted time */
  current(c: Ctx) { return this.iv(this.v(c), this.tAcc)[0]; }
  currentAt(c: Ctx, t: number) { return this.iv(this.v(c), t)[0]; }
  on() { return this.edge.target > 0.5; }
  saveInto(o: number[]) { o.push(this.edge.from, this.edge.target, this.edge.t0); }
  restoreFrom(s: number[], k: number) {
    if (s.length >= k + 3) { const e = new Edge(0, this.edge.tr); e.from = s[k]; e.target = s[k + 1]; e.t0 = s[k + 2]; this.edge = e; }
  }
  canFire(c: Ctx) { return this.vzc === null || Math.abs(this.v(c)) < this.vzc; }
  /** a discrete change is due at the solution with command `cmd` */
  event(c: Ctx, t: number, cmd: boolean) {
    // a firing completes its turn-on before the holding current is judged
    if (this.on()) return !cmd && !this.edge.moving(t) && this.belowHolding(this.currentAt(c, t));
    return cmd && this.canFire(c);
  }
  /** Triac::accept: true when the state changed */
  accept(c: Ctx, t: number, cmd: boolean, dc: boolean): boolean {
    const fire = !this.on() && cmd && (dc || this.canFire(c));
    const quench = this.on() && !cmd && (dc || (!this.edge.moving(t) && this.belowHolding(this.currentAt(c, t))));
    this.tAcc = t;
    if (fire || quench) {
      const v = fire ? 1 : 0;
      if (dc) this.edge = new Edge(v, this.edge.tr);
      else this.edge.go(t, v);
      return true;
    }
    return false;
  }
  nextBreakpoint(t: number) { return this.edge.nextBreakpoint(t); }
  setNow(on: boolean) { this.edge = new Edge(on ? 1 : 0, this.edge.tr); }
  snap(): [Edge, number] { return [this.edge.clone(), this.tAcc]; }
  unsnap(s: [Edge, number]) { this.edge = s[0].clone(); this.tAcc = s[1]; }
}

/** ssr.rs LedCmd: an LED input with hysteresis (lit at if_on, dark below if_off) and turn-on / turn-off delays */
export class LedCmd {
  lit = false; cmd = false; pend: [number, boolean] | null = null;
  constructor(public led: CLed, public ifOn: number, public ifOff: number, public tOn: number, public tOff: number) {}
  saveInto(o: number[]) { const [pt, pv] = this.pend ? [this.pend[0], this.pend[1] ? 1 : 0] : [-1, 0]; o.push(this.lit ? 1 : 0, this.cmd ? 1 : 0, pt, pv); }
  restoreFrom(s: number[], k: number) {
    if (s.length >= k + 4) { this.lit = s[k] !== 0; this.cmd = s[k + 1] !== 0; this.pend = s[k + 2] >= 0 ? [s[k + 2], s[k + 3] !== 0] : null; }
  }
  cls(i: number) { return this.lit ? i >= this.ifOff : i >= this.ifOn; }
  event(c: Ctx) { return this.cls(this.led.current(c)) !== this.lit; }
  /** true when lit or cmd changed */
  accept(c: Ctx, t: number, dc: boolean): boolean {
    let ch = false;
    const l = this.cls(this.led.current(c));
    if (l !== this.lit) {
      this.lit = l; ch = true;
      if (dc) { this.cmd = l; this.pend = null; }
      else if (l === this.cmd) this.pend = null;
      else this.pend = [t + (l ? this.tOn : this.tOff), l];
    }
    if (this.pend) {
      const [tp, v] = this.pend;
      if (t >= tp - 1e-15 - Math.abs(tp) * 1e-13) { this.cmd = v; this.pend = null; ch = true; }
    }
    return ch;
  }
  nextBreakpoint(t: number) { return this.pend && this.pend[0] > t ? this.pend[0] : Infinity; }
  snap(): [boolean, boolean, [number, boolean] | null] { return [this.lit, this.cmd, this.pend ? [this.pend[0], this.pend[1]] : null]; }
  unsnap(s: [boolean, boolean, [number, boolean] | null]) { [this.lit, this.cmd] = [s[0], s[1]]; this.pend = s[2] ? [s[2][0], s[2][1]] : null; }
}
