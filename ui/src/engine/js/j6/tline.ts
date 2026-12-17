// tline with losses or a geometry: crates/bs-engine/src/devices/ext/tline.rs TLine and tline_geom.rs resolve (the single
// line) line for line. devices.ts TLine runs the ideal lossless single section; every other tline comes here (routeTline):
// a variant other than ideal (microstrip, stripline, cpwg, wire, pair, coax, twisted), r > 0, g > 0, nseg > 1, or the SPICE
// O/LTRA DC model (`ltra_dc = 1`).
// The line is cut into N lossless Branin sections (N from the attenuation at floss, one section per 0.0125 Np, 1 to 16;
// nseg overrides, up to 64), the series resistance and the shunt conductance lumped between them (half segments at both
// ends). A geometry adds two one-pole cells fitted at floss: the conductor Rdc + (Rx || Lx) with Rx = R_skin(floss) / 0.9
// and the corner at floss / 3, the dielectric a series Rd-Cd shunt with the same corner. Each section: v1 - z0 i1 = w2(t -
// td), v2 - z0 i2 = w1(t - td) with w = v + z0 i, the incoming waves from the history of accepted points (a corner of an
// outgoing wave schedules a breakpoint one delay later, the step is the section delay while waves travel, a step longer
// than the delay interpolates towards the unknown present wave); at DC v1 = v2 and i1 = -i2. A- and B- tied by rref.
// `ltra_dc = 1` (tline.rs dc_model, SPICE's O/LTRA DC) replaces the DC equations with a series resistance R len from A+ to
// B+ and a return current source (B- to A-): v(A+)-v(B+)-R len i = 0, pin currents +i, -i, -i, +i, no rref tie, and the
// ladder's internal nodes and branch currents held at the DC steady state so a transient after the operating point starts
// settled. It needs the ideal variant with g = 0 and rref = 0; the transient and AC models are unchanged.
import type { BscPart } from '../../types';
import { Dev, nv, at, stG, row, type Ctx, type LteRec, type ParamSpec } from '../devices';
import { qhist, recState, ag0 } from '../devices';
import { engineValue } from '../../format';
import { Cap2 } from '../j1/common';
import { solCtx } from './common-b';
import type { DevCtor } from './index';

const C0 = 299_792_458, MU0 = 1.25663706212e-6, ETA0 = MU0 * C0, RHO_CU = 1.72e-8, OZ_CU = 34.79e-6, PI = Math.PI;
const TD_WIRE = 1e-12, MAX_BPS = 20000;
/** tline_geom.rs SINGLE: the geometries of the single line */
const SINGLE = ['ideal', 'microstrip', 'stripline', 'cpwg', 'wire', 'pair', 'coax', 'twisted'];

/** Rust's f64 Display (shortest round trip, never an exponent; inf / NaN) for the error texts */
function fmt(v: number): string {
  if (Number.isNaN(v)) return 'NaN';
  if (!Number.isFinite(v)) return v > 0 ? 'inf' : '-inf';
  const s = String(v);
  const m = /^(-?)(\d)(?:\.(\d+))?e([+-]\d+)$/.exec(s);
  if (!m) return s;
  const [, sg, a, b = '', e] = m, ex = Number(e), digits = a + b;
  if (ex < 0) return `${sg}0.${'0'.repeat(-ex - 1)}${digits}`;
  return sg + (digits.length <= ex + 1 ? digits + '0'.repeat(ex + 1 - digits.length) : `${digits.slice(0, ex + 1)}.${digits.slice(ex + 1)}`);
}

// ---------------------------------------------------------------- tline_geom.rs formulas
const awgD = (n: number) => 0.127e-3 * Math.pow(92, (36 - n) / 39);
function agm(a: number, b: number) {
  if (b === 0) return 0;
  for (let k = 0; k < 60; k++) { const an = 0.5 * (a + b), bn = Math.sqrt(a * b); if (Math.abs(an - bn) <= 1e-16 * an) return an; a = an; b = bn; }
  return a;
}
const kRatio = (k: number, kp: number) => agm(1, k) / agm(1, kp);
function hjZ01(u: number) { const f = 6 + (2 * PI - 6) * Math.exp(-Math.pow(30.666 / u, 0.7528)); return ETA0 / (2 * PI) * Math.log(f / u + Math.sqrt(1 + 4 / (u * u))); }
function hjEeff(u: number, er: number) {
  const a = 1 + Math.log((Math.pow(u, 4) + Math.pow(u / 52, 2)) / (Math.pow(u, 4) + 0.432)) / 49 + Math.log(1 + Math.pow(u / 18.1, 3)) / 18.7;
  const b = 0.564 * Math.pow((er - 0.9) / (er + 3), 0.053);
  return 0.5 * (er + 1) + 0.5 * (er - 1) * Math.pow(1 + 10 / u, -a * b);
}
function hjDw(u: number, th: number, er: number): [number, number] {
  if (th <= 0) return [0, 0];
  const coth = 1 / Math.tanh(Math.sqrt(6.517 * u));
  const du1 = th / PI * Math.log(1 + 4 * Math.E / (th * coth * coth));
  return [du1, 0.5 * (1 + 1 / Math.cosh(Math.sqrt(Math.max(0, er - 1)))) * du1];
}
/** Hammerstad-Jensen microstrip with the strip-thickness correction: (Z0, eps_eff) */
export function microstrip(w: number, h: number, t: number, er: number): [number, number] {
  const u = w / h, [du1, dur] = hjDw(u, t / h, er), u1 = u + du1, ur = u + dur;
  const z0 = hjZ01(ur) / Math.sqrt(hjEeff(ur, er));
  const ee = hjEeff(ur, er) * Math.pow(hjZ01(u1) / hjZ01(ur), 2);
  return [z0, ee];
}
/** Cohn's exact zero-thickness stripline, plane spacing b */
export function striplineCohn(w: number, b: number, er: number) { const x = PI * w / (2 * b); return ETA0 / (4 * Math.sqrt(er)) * kRatio(1 / Math.cosh(x), Math.tanh(x)); }
/** Wheeler's stripline with thickness: trace w, t centred between planes b apart */
export function stripline(w: number, b: number, t: number, er: number) {
  let wp = w / (b - t);
  if (t > 0) {
    const x = t / b, m = 2 / (1 + 2 / 3 * x / (1 - x));
    wp += x / (PI * (1 - x)) * (1 - 0.5 * Math.log(Math.pow(x / (2 - x), 2) + Math.pow(0.0796 * x / (w / b + 1.1 * x), m)));
  }
  const a = 8 / (PI * wp);
  return 30 / Math.sqrt(er) * Math.log(1 + 4 / (PI * wp) * (a + Math.sqrt(a * a + 6.27)));
}
/** conductor-backed coplanar waveguide (Ghione-Naldi, zero thickness): (Z0, eps_eff) */
export function cpwg(w: number, s: number, h: number, er: number): [number, number] {
  const k = w / (w + 2 * s), a = PI * w / (4 * h), b = PI * (w + 2 * s) / (4 * h);
  const k3 = Math.tanh(a) / Math.tanh(b);
  // complementary moduli from the geometry, not sqrt(1 - k^2) (k3 rounds to 1 for a wide strip)
  const kp = 2 * Math.sqrt(s * (w + s)) / (w + 2 * s);
  const sa = 1 / Math.cosh(a), sb = 1 / Math.cosh(b);
  const k3p = Math.sqrt(Math.max(0, (sa - sb) * (sa + sb))) / Math.tanh(b);
  const k1 = kRatio(k, kp), k3r = kRatio(k3, k3p), q = k3r / k1;
  const ee = (1 + er * q) / (1 + q);
  return [60 * PI / Math.sqrt(ee) / (k1 + k3r), ee];
}
function sleeve(x: number, d: number, ins: number, er: number) {
  if (ins <= 0 || er <= 1) return 1;
  const xin = Math.min(Math.log((d + 2 * ins) / d), x);
  return x / (x - xin + xin / er);
}

/** tline_geom.rs Mode: one propagating mode with its per-length parameters */
export interface Mode { z0: number; v: number; rdc: number; ks: number; r0: number; g0: number; tan: number }
const mL = (m: Mode) => m.z0 / m.v;
const mC = (m: Mode) => 1 / (m.z0 * m.v);
const lossless = (m: Mode) => m.rdc === 0 && m.ks === 0 && m.r0 === 0 && m.g0 === 0 && m.tan === 0;
/** Mode::r_x: conductor resistance and internal reactance per length at f */
function rX(m: Mode, f: number): [number, number] {
  const rac2 = m.ks * m.ks * Math.max(f, 0);
  if (rac2 <= 0) return [m.rdc + m.r0, 0];
  const r = Math.sqrt(m.rdc * m.rdc + rac2);
  return [r + m.r0, rac2 / r];
}
/** Mode::alpha: attenuation in Np/m at f (Re of gamma = sqrt((R + jwL + jX)(G + jwC))) */
export function alpha(m: Mode, f: number): number {
  if (f <= 0) return Math.sqrt(Math.max(rX(m, 0)[0] * m.g0, 0));
  const w = 2 * PI * f, [r, x] = rX(m, f);
  const zr = r, zi = w * mL(m) + x, yr = m.g0 + 2 * PI * f * mC(m) * m.tan, yi = w * mC(m);
  if (Math.hypot(zr, zi) === 0 || Math.hypot(yr, yi) === 0) return 0;
  const pr = zr * yr - zi * yi, pi = zr * yi + zi * yr, n = Math.hypot(pr, pi);
  if (n === 0) return 0;
  return Math.max(0, Math.sqrt(Math.max(0, 0.5 * (n + pr))));
}
export interface Line { len: number; m: Mode; floss: number }

const DEFAULTS: Record<string, Record<string, number>> = {
  ideal: { z0: 50, len: 1, vf: 0.66 },
  microstrip: { len: 0.1, w: 3.0e-3, h: 1.6e-3, t: 35e-6, er: 4.5, tand: 0.02 },
  stripline: { len: 0.1, w: 0.24e-3, h: 0.3e-3, t: 35e-6, er: 4.2, tand: 0.02 },
  cpwg: { len: 0.05, w: 1.0e-3, s: 0.2e-3, h: 0.8e-3, t: 35e-6, er: 4.5, tand: 0.02 },
  wire: { len: 1, d: 1.0e-3, h: 5.0e-3, ins: 0, er: 1, tand: 0 },
  pair: { len: 1, d: 1.0e-3, s: 6.0e-3, ins: 0, er: 1, tand: 0 },
  coax: { len: 1, d: 0.81e-3, dout: 2.95e-3, er: 2.25, tand: 2e-4, tsh: 0.15e-3 },
  twisted: { len: 1, d: 0.511e-3, ins: 0.2e-3, er: 2.3, ereff: 2, tand: 2e-4, twist: 30 },
};
/** tline_geom.rs P::get: numbers, SI text, booleans */
function pget(pm: Record<string, any>, k: string): number | undefined {
  const v = pm[k];
  if (typeof v === 'number') return v;
  if (typeof v === 'boolean') return v ? 1 : 0;
  if (typeof v === 'string') { const x = engineValue(v); return Number.isNaN(x) ? undefined : x; }
  return undefined;
}
/** tline_geom.rs resolve for the single line: the line, or the message naming the bad key */
export function resolve(variant: string | undefined, pm: Record<string, any>): Line | string {
  const geom = variant ?? 'ideal';
  if (!SINGLE.includes(geom)) return `variant ${geom} is unknown. Allowed values: ${SINGLE.join(', ')}`;
  const dft = DEFAULTS[geom];
  const need = (k: string): number | string => { const v = pget(pm, k) ?? dft[k]; if (v === undefined) return `parameter ${k} is missing`; if (!(v > 0) || !Number.isFinite(v)) return `parameter ${k} = ${fmt(v)} must be > 0`; return v; };
  const opt = (k: string, d: number) => pget(pm, k) ?? dft[k] ?? d;
  const num = (k: string, d: number) => pget(pm, k) ?? d;
  const len = need('len'); if (typeof len === 'string') return len;
  const rho = num('rho', RHO_CU); if (!(rho > 0)) return `parameter rho = ${fmt(rho)} must be > 0`;
  const floss = num('floss', 100e6); if (!(floss > 0)) return `parameter floss = ${fmt(floss)} must be > 0`;
  const tand = Math.max(opt('tand', 0), 0);
  const ksk = Math.sqrt(PI * MU0 * rho);
  const thick = () => { const oz = pget(pm, 'oz'); return oz !== undefined && oz > 0 ? oz * OZ_CU : Math.max(opt('t', 35e-6), 0); };
  const dia = (): number | string => {
    const a = pget(pm, 'mm2');
    if (a !== undefined) { if (a > 0 && Number.isFinite(a)) return 2 * Math.sqrt(a * 1e-6 / PI); return `parameter mm2 = ${fmt(a)} must be greater than 0`; }
    const n = pget(pm, 'awg');
    if (n !== undefined) return Number.isFinite(n) && n >= -3 && n <= 60 ? awgD(n) : `parameter awg = ${fmt(n)} is out of range. Allowed values: -3 (0000) to 60`;
    return need('d');
  };
  const tanEff = (er: number, ee: number) => (tand === 0 ? 0 : er - 1 < 1e-9 ? 0 : Math.max(tand * er / ee * (ee - 1) / (er - 1), 0));
  const eo = pget(pm, 'ereff') ?? dft.ereff;
  const ereffOverride = eo !== undefined && eo >= 1 ? eo : undefined;
  const erOf = (): number | string => { const er = opt('er', 1); return er >= 1 ? er : `parameter er = ${fmt(er)} must be >= 1`; };
  const mode = (z0: number, ee: number, rdc: number, ks: number, tan: number): Mode => ({ z0, v: C0 / Math.sqrt(ee), rdc, ks, r0: 0, g0: 0, tan });
  let m: Mode;
  if (geom === 'ideal') {
    const z0 = need('z0'); if (typeof z0 === 'string') return z0;
    const td = num('td', 0);
    let v: number;
    if (td > 0) v = len / td;
    else { const vf = opt('vf', 0.66); if (!(vf > 0 && vf <= 1)) return `parameter vf = ${fmt(vf)} must be in (0, 1]`; v = vf * C0; }
    const r0 = num('r', 0), g0 = num('g', 0);
    if (r0 < 0 || g0 < 0) return 'parameters r and g must be >= 0';
    m = { z0, v, rdc: 0, ks: 0, r0, g0, tan: 0 };
  } else if (geom === 'microstrip' || geom === 'stripline' || geom === 'cpwg') {
    const w = need('w'); if (typeof w === 'string') return w;
    const h = need('h'); if (typeof h === 'string') return h;
    const t = thick();
    const er = erOf(); if (typeof er === 'string') return er;
    const rdc = t > 0 ? rho / (w * t) : 0;
    if (geom === 'microstrip') {
      const u = w / h, [z0, ee] = microstrip(w, h, t, er);
      // strip (current on the side facing the plane) + ground plane (Pucel 1968)
      const gpl = u / (u + 5.8 + 0.03 / u);
      m = mode(z0, ee, rdc, t > 0 ? ksk / w * (1 + gpl) : 0, tanEff(er, ee));
    } else if (geom === 'stripline') {
      const b = 2 * h + t;
      m = mode(stripline(w, b, t, er), er, rdc, t > 0 ? ksk * (0.5 / w + 0.5 / (w + 2 * b)) : 0, tand);
    } else {
      const s = need('s'); if (typeof s === 'string') return s;
      const [z0, ee] = cpwg(w, s, h, er);
      m = mode(z0, ee, rdc, t > 0 ? ksk / w * 1.2 : 0, tanEff(er, ee));
    }
  } else if (geom === 'wire' || geom === 'pair' || geom === 'twisted') {
    const d = dia(); if (typeof d === 'string') return d;
    const ins = Math.max(opt('ins', 0), 0);
    const er = erOf(); if (typeof er === 'string') return er;
    const rw = 4 * rho / (PI * d * d);
    let x: number, prox: number, scale: number, nwire: number;
    if (geom === 'wire') {
      const h = need('h'); if (typeof h === 'string') return h;
      if (2 * h <= d) return `h = ${fmt(h)} m must be more than d/2 = ${fmt(d / 2)} m (wire centre above the plane)`;
      const a = 2 * h / d;
      [x, prox, scale, nwire] = [Math.acosh(a), a / Math.sqrt(a * a - 1), 2 * PI, 1];
    } else {
      let s = pget(pm, 's');
      if (s === undefined) { if (geom === 'twisted') s = d + 2 * ins; else { const q = need('s'); if (typeof q === 'string') return q; s = q; } }
      if (s <= d) return `s = ${fmt(s)} m must be more than the wire diameter d = ${fmt(d)} m`;
      const a = s / d;
      [x, prox, scale, nwire] = [Math.acosh(a), a / Math.sqrt(a * a - 1), PI, 2];
    }
    const ee = ereffOverride ?? sleeve(x, d, ins, er);
    const z0 = ETA0 / (scale * Math.sqrt(ee)) * x;
    const erT = ereffOverride !== undefined ? Math.max(ee, er) : er;
    m = mode(z0, ee, nwire * rw, nwire * ksk / (PI * d) * prox, tanEff(erT, ee));
    if (geom === 'twisted') {
      const s = pget(pm, 's') ?? d + 2 * ins;
      const tw = Math.max(opt('twist', 30), 0);
      const k = 1 / Math.cos(Math.atan(PI * s * tw));
      m.v /= k; m.rdc *= k; m.ks *= k;
    }
  } else {
    // coax
    const d = dia(); if (typeof d === 'string') return d;
    const dout = need('dout'); if (typeof dout === 'string') return dout;
    if (dout <= d) return `dout = ${fmt(dout)} m must be more than the inner diameter d = ${fmt(d)} m`;
    const er = erOf(); if (typeof er === 'string') return er;
    const tsh = Math.max(opt('tsh', 0.15e-3), 0);
    const z0 = ETA0 / (2 * PI * Math.sqrt(er)) * Math.log(dout / d);
    const rdc = 4 * rho / (PI * d * d) + (tsh > 0 ? rho / (PI * (dout + tsh) * tsh) : 0);
    m = mode(z0, er, rdc, ksk / PI * (1 / d + 1 / dout), tand);
  }
  return { len, m, floss };
}

// ---------------------------------------------------------------- history (tline.rs Hist)
class Hist {
  buf: [number, number, number][] = [];
  bps: number[] = [];
  tActive = -Infinity;
  constructor(public td: number, public scale: number) {}
  tail() { return this.buf.length ? this.buf[this.buf.length - 1] : null; }
  active(t: number) { return this.td >= TD_WIRE && t - this.tActive < 4 * this.scale; }
  seed(t: number, w0: number, w1: number) { this.buf = [[t, w0, w1]]; this.bps = []; this.tActive = -Infinity; }
  at(t: number): [number, number] {
    const b = this.buf, n = b.length;
    if (n === 0) return [0, 0];
    if (t <= b[0][0]) return [b[0][1], b[0][2]];
    if (t >= b[n - 1][0]) return [b[n - 1][1], b[n - 1][2]];
    let lo = 0, hi = n;
    while (lo < hi) { const m = (lo + hi) >> 1; if (b[m][0] <= t) lo = m + 1; else hi = m; }
    const [t0, a0, c0] = b[lo - 1], [t1, a1, c1] = b[lo], a = (t - t0) / (t1 - t0);
    return [a0 + a * (a1 - a0), c0 + a * (c1 - c0)];
  }
  push(t: number, w0: number, w1: number) {
    const b = this.buf, last = b[b.length - 1];
    if (last && t <= last[0]) { b[b.length - 1] = [last[0], w0, w1]; return; }
    b.push([t, w0, w1]);
    const n = b.length, w = [w0, w1];
    if (n >= 2) {
      // activity: the change over one line delay at the present rate is above 0.1 %
      const p = b[n - 2];
      for (let k = 0; k < 2; k++) if (Math.abs(w[k] - p[1 + k]) / (t - p[0]) * this.scale > 1e-3 * (Math.max(Math.abs(w[k]), Math.abs(p[1 + k])) + 1e-3)) { this.tActive = t; break; }
    }
    if (n >= 3) {
      const [t0, ...q0] = b[n - 3], [t1, ...q1] = b[n - 2], [t2, ...q2] = b[n - 1];
      // a corner: the slope changes by more than 20 % and the kink is visible over the longer of the two steps
      const hmax = Math.max(t2 - t1, t1 - t0);
      let corner = false;
      for (let k = 0; k < 2 && !corner; k++) {
        const s1 = (q1[k] - q0[k]) / (t1 - t0), s2 = (q2[k] - q1[k]) / (t2 - t1), ds = Math.abs(s2 - s1);
        const mag = Math.max(Math.abs(q0[k]), Math.abs(q1[k]), Math.abs(q2[k]));
        corner = ds > 0.2 * Math.max(Math.abs(s1), Math.abs(s2)) && ds * hmax > 1e-4 * mag + 1e-6;
      }
      const bp = t1 + this.td;
      if (corner && this.td >= TD_WIRE && bp > t2 * (1 + 1e-12) + 1e-18 && this.bps.length < MAX_BPS && (!this.bps.length || bp > this.bps[this.bps.length - 1])) this.bps.push(bp);
    }
    // queries from now on are at t' - td with t' > t
    const tq = t - this.td;
    let drop = 0;
    while (b.length - drop > 3 && b[drop + 1][0] <= tq) drop++;
    if (drop) b.splice(0, drop);
    let k = 0;
    while (k < this.bps.length && this.bps[k] <= t) k++;
    if (k) this.bps.splice(0, k);
  }
  nextBp(t: number) { for (const x of this.bps) if (x > t) return x; return Infinity; }
}

/** devices.ts JCoil: an inductor between local nodes on a branch row, its flux l i the integration state */
class Coil {
  i = 0; v = 0; i2 = 0;
  stampA(c: Ctx, a: number, b: number, br: number, l: number) { at(c, row(a), br, 1); at(c, row(b), br, -1); at(c, br, row(a), 1); at(c, br, row(b), -1); at(c, br, br, -ag0(c) * l); }
  stampZ(c: Ctx, br: number, l: number) { c.z[br] += qhist(c, l * this.i, l * this.i2, this.v); }
  accept(c: Ctx, a: number, b: number, br: number) { this.v = nv(c, a) - nv(c, b); this.i2 = this.i; this.i = c.x[br]; }
  rec(c: Ctx, o: LteRec, a: number, b: number, br: number, l: number) { recState(c, o, l * (c.dc ? this.i : c.x[br]), nv(c, a) - nv(c, b), true); }
}

type El = { k: 'res'; a: number; b: number; g: number } | { k: 'ind'; a: number; b: number; l: number; br: number; coil: Coil } | { k: 'cap'; a: number; b: number; c: number; cap: Cap2 | null };
interface Sec { p1: number; r1: number; p2: number; r2: number; b1: number; b2: number; hist: Hist }

/** tline.rs TLine: the lossy / geometry line as N sections with lumped losses */
class TLineX extends Dev {
  spec: ParamSpec = {};
  perStep = true;
  ok = false; z0 = 50; rref = 1e-3;
  /** tline.rs ltra_dc: the DC equations follow SPICE's O/LTRA element, not the line's own 2-port DC limit */
  ltraDc = false;
  ln: Line | null = null;
  nNodes = 4; nBr = 0;
  els: El[] = []; secs: Sec[] = [];
  xs: Float64Array | null = null;
  lastT = 0;
  setup() {
    const prev = this.secs.length ? this.save() : null;
    this.ok = false; this.nBranch = 0; this.nInternal = 0; this.open = true; this.loadDiags = []; this.ltraDc = false;
    const sp = this.part.p ?? {}, v = this.part.variant ?? 'ideal';
    let r = resolve(this.part.variant, sp);
    if (typeof r !== 'string') {
      const m = r.m, td = r.len / m.v;
      const finite = Number.isFinite(m.z0) && m.z0 > 0 && Number.isFinite(m.v) && m.v > 0 && [m.rdc, m.ks, m.r0, m.g0].every(Number.isFinite);
      if (!(finite && Number.isFinite(r.len) && Number.isFinite(td) && td > 0)) r = 'the geometry gives no finite impedance and delay (a dimension near 1e308 or 1e-308)';
    }
    const ltraDc = (pget(sp, 'ltra_dc') ?? 0) >= 0.5;
    if (ltraDc && typeof r !== 'string') {
      // tline.rs line_of: the SPICE O/LTRA DC model is a constant series resistance between A+ and B+ and an ideal
      // return current source: no shunt, skin or dielectric cells, and no rref tie (the reference pins are the current
      // source's)
      const constantR = r.m.rdc === 0 && r.m.ks === 0 && r.m.tan === 0 && r.m.g0 === 0;
      if (!(v === 'ideal' && constantR && (pget(sp, 'rref') ?? 1e-3) === 0)) r = 'ltra_dc = 1 needs the ideal variant, g = 0 and rref = 0';
    }
    if (typeof r === 'string') {
      this.loadDiags = [{ code: 'E_PARAM', message: `${this.id} (tline ${v}): ${r}.`, fix: `Fix the ${this.id} parameters.`, severity: 'error' }];
      return;
    }
    this.ltraDc = ltraDc;
    const ln = this.ln = r, m = ln.m;
    // lumped-loss error ~ (alpha l) / N: one section per 0.0125 Np keeps it near 0.3 % of the step
    const nAuto = lossless(m) ? 1 : Math.min(Math.max(Math.ceil(alpha(m, ln.floss) * ln.len / 0.0125), 1), 16);
    const ns = Math.round(pget(sp, 'nseg') ?? 0);
    const nseg = ns >= 1 ? Math.min(ns, 64) : nAuto;
    this.z0 = m.z0;
    this.rref = Math.max(pget(sp, 'rref') ?? 1e-3, 0);
    this.nNodes = 4; this.nBr = 0; this.els = []; this.secs = [];
    this.topology(nseg);
    this.nInternal = this.nNodes - 4; this.nBranch = this.nBr;
    this.ok = true; this.open = false;
    if (prev) this.restore(prev);
  }
  node() { return this.nNodes++; }
  branch() { return this.nBr++; }
  /** (Rdc + r, Rx cell, Lx cell) per metre for the series blocks */
  seriesVals(): [number, number, number] {
    const m = this.ln!.m, rdc = m.rdc + m.r0;
    if (m.ks > 0) {
      const f = this.ln!.floss, rs = Math.sqrt(m.rdc * m.rdc + m.ks * m.ks * f) - m.rdc, rx = rs / 0.9;
      return [rdc, rx, rx / (2 * PI * f / 3)];
    }
    return [rdc, 0, 0];
  }
  /** series block from a to b (or a new node), fraction f of the line: the far node */
  series(a: number, f0: number, b: number | null): number {
    const [rdc, rx, lx] = this.seriesVals(), f = f0 * this.ln!.len, r = rdc * f;
    const end = b ?? this.node();
    if (rx > 0) {
      let mid = a;
      if (r > 0) { mid = this.node(); this.els.push({ k: 'res', a, b: mid, g: 1 / r }); }
      this.els.push({ k: 'res', a: mid, b: end, g: 1 / (rx * f) });
      this.els.push({ k: 'ind', a: mid, b: end, l: lx * f, br: this.branch(), coil: new Coil() });
    } else if (r > 0) this.els.push({ k: 'res', a, b: end, g: 1 / r });
    return end;
  }
  hasSeries() { const m = this.ln!.m; return m.rdc + m.r0 > 0 || m.ks > 0; }
  /** shunt block at node n against reference node r (fraction f) */
  shunt(n: number, r: number, f0: number) {
    const m = this.ln!.m, f = f0 * this.ln!.len;
    if (m.g0 > 0) this.els.push({ k: 'res', a: n, b: r, g: m.g0 * f });
    if (m.tan > 0) {
      const w = 2 * PI * this.ln!.floss, gc = w * mC(m) * m.tan / 0.9, cd = gc / (w / 3), k = this.node();
      this.els.push({ k: 'res', a: n, b: k, g: gc * f });
      this.els.push({ k: 'cap', a: k, b: r, c: cd * f, cap: null });
    }
  }
  topology(n: number) {
    const ap = 0, am = 1, bp = 2, bm = 3, ln = this.ln!;
    const ser = this.hasSeries(), sh = ln.m.g0 > 0 || ln.m.tan > 0, f = 1 / n, td = ln.len / ln.m.v / n;
    let cur = ser ? this.series(ap, 0.5 * f, null) : ap;
    for (let k = 0; k < n; k++) {
      const last = k + 1 === n, p1 = cur;
      if (sh) this.shunt(p1, am, 0.5 * f);
      const r2 = last ? bm : am, p2 = last && !ser ? bp : this.node();
      const b1 = this.branch(), b2 = this.branch();
      this.secs.push({ p1, r1: am, p2, r2, b1, b2, hist: new Hist(td, td * n) });
      if (sh) this.shunt(p2, r2, 0.5 * f);
      if (last) { if (ser) this.series(p2, 0.5 * f, bp); cur = bp; } else cur = ser ? this.series(p2, f, null) : p2;
    }
  }
  /** a local node's net (0..3 the pins, then the internal nodes) and a local branch's row */
  u(k: number) { return k < 4 ? this.n[k] : this.internal[k - 4]; }
  b(k: number) { return this.br + k; }
  capOf(e: El & { k: 'cap' }) { if (!e.cap) e.cap = new Cap2(this.u(e.a), this.u(e.b)); return e.cap; }
  waves(c: Ctx, s: Sec): [number, number] {
    const v1 = nv(c, this.u(s.p1)) - nv(c, this.u(s.r1)), v2 = nv(c, this.u(s.p2)) - nv(c, this.u(s.r2));
    return [v1 + this.z0 * c.x[this.b(s.b1)], v2 + this.z0 * c.x[this.b(s.b2)]];
  }
  interp(c: Ctx, s: Sec): number | null {
    const tl = s.hist.tail(), tq = c.t - s.hist.td;
    if (tl && tq > tl[0] && c.t > tl[0]) return Math.min(1, Math.max(0, (tq - tl[0]) / (c.t - tl[0])));
    return null;
  }
  /** tline.rs dc_model (`ltra_dc = 1`): a branch current `i` through the series resistance `r len` from A+ to B+ (a
   *  short when it is 0), the same current entering B- and leaving A- (ngspice's LTRA carries the return current with
   *  an ideal current source), and the ladder's internal nodes and branch currents at its DC steady state for that
   *  current (the voltage drops of a wire of resistance `r len`), so a transient after the operating point starts
   *  settled. */
  stampLtraDc(c: Ctx) {
    const [ap, am, bp, bm] = [0, 1, 2, 3].map(k => row(this.u(k)));
    const n = this.secs.length, rtot = this.ln!.m.r0 * this.ln!.len, bi = this.b(0);
    // branch row: v(A+) - v(B+) - R i = 0
    at(c, bi, ap, 1); at(c, bi, bp, -1); at(c, bi, bi, -rtot);
    // KCL: i into A+ and B-, out of B+ and A-
    at(c, ap, bi, 1); at(c, bp, bi, -1); at(c, bm, bi, 1); at(c, am, bi, -1);
    // section branch currents: i1 = i, i2 = -i (the first i1 is `bi` itself)
    for (let k = 0; k < n; k++) {
      const b1 = this.b(2 * k), b2 = this.b(2 * k + 1);
      if (k > 0) { at(c, b1, b1, 1); at(c, b1, bi, -1); }
      at(c, b2, b2, 1); at(c, b2, bi, 1);
    }
    if (rtot === 0) {
      // no series element: the ladder has no internal node at n = 1 (with nseg > 1 its nodes are all at v(A+))
      for (let k = 4; k < this.nNodes; k++) { const p = row(this.u(k)); at(c, p, p, 1); at(c, p, ap, -1); }
    } else {
      for (let k = 0; k < n; k++) {
        const p1 = row(this.u(4 + 2 * k)), p2 = row(this.u(4 + 2 * k + 1));
        // the ladder's DC steady state: section k sits at ((k + 0.5) / n) R from A+; its last port is referred to
        // B- (r1 = A-, r2 = B-), the others to A-
        const cc = ((k + 0.5) / n) * rtot;
        for (const p of [p1, p2]) { at(c, p, p, 1); at(c, p, ap, -1); at(c, p, bi, cc); }
        if (k + 1 === n) { at(c, p2, bm, -1); at(c, p2, am, 1); }
      }
    }
  }
  stampA(c: Ctx) {
    if (!this.ok) return;
    this.xs = c.x;
    // a start without a DC point (at rest): the histories start from the present waves (tline.rs seeds at the first DC load)
    for (const s of this.secs) if (!s.hist.buf.length) { const [w0, w1] = this.waves(c, s); s.hist.seed(c.tp ?? c.t, w0, w1); }
    // ltra_dc's DC is stamped by stampLtraDc, which never ties the reference pins
    if (c.dc && this.ltraDc) { this.stampLtraDc(c); return; }
    for (const e of this.els) {
      if (e.k === 'res') stG(c, this.u(e.a), this.u(e.b), e.g);
      else if (e.k === 'ind') e.coil.stampA(c, this.u(e.a), this.u(e.b), this.b(e.br), e.l);
      else this.capOf(e).stampA(c, e.c);
    }
    if (this.rref > 0) stG(c, this.n[1], this.n[3], 1 / this.rref);
    const z = this.z0;
    for (const s of this.secs) {
      const p1 = row(this.u(s.p1)), r1 = row(this.u(s.r1)), p2 = row(this.u(s.p2)), r2 = row(this.u(s.r2)), b1 = this.b(s.b1), b2 = this.b(s.b2);
      // KCL: i1 into p1 out of r1, i2 into p2 out of r2
      at(c, p1, b1, 1); at(c, r1, b1, -1); at(c, p2, b2, 1); at(c, r2, b2, -1);
      if (c.dc) {
        // v1 - v2 = 0, i1 + i2 = 0
        at(c, b1, p1, 1); at(c, b1, r1, -1); at(c, b1, p2, -1); at(c, b1, r2, 1); at(c, b2, b1, 1); at(c, b2, b2, 1);
        continue;
      }
      at(c, b1, p1, 1); at(c, b1, r1, -1); at(c, b1, b1, -z); at(c, b2, p2, 1); at(c, b2, r2, -1); at(c, b2, b2, -z);
      const a = this.interp(c, s);
      // a step longer than the delay: E1 = (1 - a) w2(tail) + a w2(t), E2 likewise, the unknown part moved to the left side
      if (a !== null) { at(c, b1, p2, -a); at(c, b1, r2, a); at(c, b1, b2, -a * z); at(c, b2, p1, -a); at(c, b2, r1, a); at(c, b2, b1, -a * z); }
    }
  }
  stampZ(c: Ctx) {
    if (!this.ok) return;
    for (const e of this.els) {
      if (e.k === 'ind') e.coil.stampZ(c, this.b(e.br), e.l);
      else if (e.k === 'cap') this.capOf(e).stampZ(c, e.c);
    }
    if (c.dc) return;
    for (const s of this.secs) {
      const b1 = this.b(s.b1), b2 = this.b(s.b2), a = this.interp(c, s);
      if (a !== null) { const tl = s.hist.tail()!; c.z[b1] += (1 - a) * tl[2]; c.z[b2] += (1 - a) * tl[1]; continue; }
      const w = s.hist.at(c.t - s.hist.td);
      c.z[b1] += w[1]; c.z[b2] += w[0];
    }
  }
  accept(cl: Ctx) {
    if (!this.ok) { this.pinI = this.n.map(() => 0); return; }
    // the charges and fluxes (engine.rs States, loaded at the solution), the waves and pin currents at the solution
    for (const e of this.els) {
      if (e.k === 'ind') e.coil.accept(cl, this.u(e.a), this.u(e.b), this.b(e.br));
      else if (e.k === 'cap') this.capOf(e).accept(cl, e.c);
    }
    const c = solCtx(cl, this.xs);
    for (const s of this.secs) {
      const [w0, w1] = this.waves(c, s);
      if (c.dc || !s.hist.buf.length) s.hist.seed(c.t, w0, w1); else s.hist.push(c.t, w0, w1);
    }
    this.lastT = c.t;
    if (c.dc && this.ltraDc) {
      // SPICE O/LTRA DC: i enters A+ and B- and leaves B+ and A- (the reference pins carry the return current)
      const i = c.x[this.b(0)];
      this.pinI = [i, -i, -i, i];
      return;
    }
    const out = [0, 0, 0, 0], add = (k: number, i: number) => { if (k < 4) out[k] += i; };
    for (const e of this.els) {
      const i = e.k === 'res' ? e.g * (nv(c, this.u(e.a)) - nv(c, this.u(e.b))) : e.k === 'ind' ? c.x[this.b(e.br)] : this.capOf(e).current();
      add(e.a, i); add(e.b, -i);
    }
    for (const s of this.secs) { const i1 = c.x[this.b(s.b1)], i2 = c.x[this.b(s.b2)]; add(s.p1, i1); add(s.r1, -i1); add(s.p2, i2); add(s.r2, -i2); }
    if (this.rref > 0) { const i = (nv(c, this.n[1]) - nv(c, this.n[3])) / this.rref; add(1, i); add(3, -i); }
    this.pinI = out;
  }
  lte(cl: Ctx, o: LteRec) {
    if (!this.ok) return;
    for (const e of this.els) {
      if (e.k === 'ind') e.coil.rec(cl, o, this.u(e.a), this.u(e.b), this.b(e.br), e.l);
      else if (e.k === 'cap') this.capOf(e).rec(cl, o, e.c);
    }
  }
  nextBreakpoint(t: number) { let b = Infinity; if (this.ok) for (const s of this.secs) b = Math.min(b, s.hist.nextBp(t)); return b; }
  /** tline.rs step_limit: the section delay while waves travel, nothing for an idle line */
  maxStep() { return this.ok && this.secs.some(s => s.hist.active(this.lastT)) ? Math.max(this.secs[0].hist.td, TD_WIRE) : Infinity; }
  save() {
    if (!this.ok) return null;
    return { h: this.secs.map(s => ({ b: s.hist.buf.map(x => x.slice()), bps: s.hist.bps.slice(), ta: s.hist.tActive, sc: s.hist.scale })), lastT: this.lastT };
  }
  /** tline.rs give_state: the histories of a line of as many sections (the ideal line of devices.ts is one section: its
   *  state is taken too, the two being one model there), each with this line's delay and the old line's activity scale */
  restore(s: any) {
    const hs = s && Array.isArray(s.h) ? s.h : s && Array.isArray(s.b) ? [s] : null;
    if (!this.ok || !hs || hs.length !== this.secs.length) return;
    hs.forEach((x: any, k: number) => { const h = this.secs[k].hist; h.buf = x.b.map((y: number[]) => y.slice()); h.bps = x.bps.slice(); h.tActive = x.ta; if (typeof x.sc === 'number') h.scale = x.sc; });
    if (typeof s.lastT === 'number') this.lastT = s.lastT;
  }
}

/** the tline parts this file runs: a geometry variant, losses (r, g), more than one section, or SPICE's O/LTRA DC model
 *  (`ltra_dc = 1`: the DC equations of tline.rs's dc_model; no nseg is needed, the route is the same device) */
export function takes(part: BscPart): boolean {
  const v = part.variant ?? 'ideal', sp = part.p ?? {};
  return v !== 'ideal' || (pget(sp, 'r') ?? 0) > 0 || (pget(sp, 'g') ?? 0) > 0 || (pget(sp, 'nseg') ?? 0) > 1 || (pget(sp, 'ltra_dc') ?? 0) >= 0.5;
}
/** JsEngine's tline: this file's TLineX for what devices.ts TLine leaves open (losses, a geometry, nseg > 1 or ltra_dc), the
 *  ideal lossless line as devices.ts runs it */
export function routeTline(base: DevCtor): DevCtor {
  return function (part: BscPart, n: number[]) { return takes(part) ? new TLineX(part, n) : new base(part, n); } as unknown as DevCtor;
}

export const DEVICES: Record<string, DevCtor> = {};
export const DISCRETE: string[] = [];
/** the DC groups stay devices.ts's (tline.rs dc_info: A+ to B+, and A- to B- through rref; an ltra_dc line has rref = 0, so
 *  only A+ to B+) */
export function dcGroups(_part: BscPart): number[][] | null { return null; }
