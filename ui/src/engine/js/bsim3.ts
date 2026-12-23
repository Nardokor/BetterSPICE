// BSIM3v3.2 MOSFET, the twin of bs-engine devices/semi/bsim3.rs: size and temperature values, drain current, substrate current, terminal charges, overlap and
// junctions. The current and the charges are dual numbers (value, slopes over Vgs, Vds, Vbs), so a conductance is the slope of the current that is stamped.

const EPSOX = 3.453133e-11, EPSSI = 1.03594e-10, KBOQ = 8.617087e-5, Q = 1.60219e-19, MAX_EXP = 5.834617425e14, MIN_EXP = 1.713908431e-15, EXP_T = 34, CTOK = 273.15;

/** a value with its slopes over Vgs, Vds and Vbs */
export type D = readonly [number, number, number, number];
type X = D | number;
const c = (x: X): D => (typeof x === 'number' ? [x, 0, 0, 0] : x);
const map = (a: D, v: number, s: number): D => [v, a[1] * s, a[2] * s, a[3] * s];
const two2 = (a: X, b: X, v: number, fa: number, fb: number): D => {
  const x = c(a), y = c(b);
  return [v, x[1] * fa + y[1] * fb, x[2] * fa + y[2] * fb, x[3] * fa + y[3] * fb];
};
const val = (x: X) => (typeof x === 'number' ? x : x[0]);
const add = (...l: X[]): D => l.reduce<D>((a, b) => two2(a, b, a[0] + val(b), 1, 1), [0, 0, 0, 0]);
const sub = (a: X, b: X): D => two2(a, b, val(a) - val(b), 1, -1);
const mul = (a: X, ...l: X[]): D => l.reduce<D>((p, b) => two2(p, b, p[0] * val(b), val(b), p[0]), c(a));
const div = (a: X, b: X): D => { const y = val(b), q = val(a) / y; return two2(a, b, q, 1 / y, -q / y); };
const neg = (a: X): D => map(c(a), -val(a), -1);
const sqrt = (a: D): D => { const r = Math.sqrt(Math.max(a[0], 0)); return map(a, r, r > 0 ? 0.5 / r : 0); };
const exp = (a: D): D => { const e = Math.exp(a[0]); return map(a, e, e); };
const ln = (a: D): D => map(a, Math.log(a[0]), 1 / a[0]);
const sq = (a: D): D => mul(a, a);

/** `1 + x` from -0.5 up, and the manual's smooth continuation below */
const above = (x: D): D => (x[0] >= -0.5 ? add(1, x) : div(add(1, mul(3, x)), add(3, mul(8, x))));
/** `1 / (1 + x)` from -0.9 up, and its continuation below */
const invAbove = (x: D): D => (x[0] >= -0.9 ? div(1, add(1, x)) : div(add(17, mul(20, x)), add(0.8, x)));

export type Bsim3Size = ReturnType<typeof bsim3Size>;
export interface Bsim3Out { ids: D; isub: D; qg: D; qb: D; qd: D; vth: number }

/** the part's `level` names a BSIM3v3 card */
export const isBsim3 = (level: number | undefined) => level === 7 || level === 8 || level === 49;

/** the parameters BSIM3v3.1 does not read */
const SINCE_32 = new Set(['toxm', 'npeak', 'alpha1', 'vfb', 'acde', 'moin', 'noff', 'voffcv', 'xl', 'xw', 'llc', 'lwc', 'lwlc', 'wlc', 'wwc', 'wwlc', 'tpb', 'tcj', 'tpbsw', 'tcjsw', 'tpbswg', 'tcjswg', 'ijth']);

/** bsim3.rs `size`: `get` reads a parameter by its lower case name, `temp` is in kelvin */
export function bsim3Size(read: (k: string) => number | undefined, pmos: boolean, temp: number) {
  const version = read('version') ?? 3.2, v31 = version > 3.0999 && version < 3.1999, get = (k: string) => (v31 && SINCE_32.has(k) ? undefined : read(k));
  const o = (k: string, d: number) => get(k) ?? d;
  const ty = pmos ? -1 : 1, t0nom = get('tnom'), tnom = t0nom === undefined ? 300.15 : t0nom + CTOK;
  const tox = o('tox', 150e-10), toxm = o('toxm', tox), cox = EPSOX / tox;
  const l = o('l', 5e-6) + o('xl', 0), w = o('w', 5e-6) + o('xw', 0), lint = o('lint', 0), wint = o('wint', 0);
  const grow = (a: [string, string], b: [string, string], cc: [string, string], na: string, nb: string) => {
    const g = ([k, d]: [string, string]) => get(k) ?? get(d) ?? 0, t0 = l ** o(na, 1), t1 = w ** o(nb, 1);
    return g(a) / t0 + g(b) / t1 + g(cc) / (t0 * t1);
  };
  const dl = lint + grow(['ll', 'll'], ['lw', 'lw'], ['lwl', 'lwl'], 'lln', 'lwn'), dw = wint + grow(['wl', 'wl'], ['ww', 'ww'], ['wwl', 'wwl'], 'wln', 'wwn');
  const dlc = o('dlc', lint) + grow(['llc', 'll'], ['lwc', 'lw'], ['lwlc', 'lwl'], 'lln', 'lwn'), dwc = o('dwc', wint) + grow(['wlc', 'wl'], ['wwc', 'ww'], ['wwlc', 'wwl'], 'wln', 'wwn');
  const leff = l - 2 * dl, weff = w - 2 * dw, lcv = l - 2 * dlc, wcv = w - 2 * dwc;
  const u = o('binunit', 1) === 1 ? 1e-6 : 1, il = u / leff, iw = u / weff;
  const b = (k: string, d: number) => o(k, d) + o('l' + k, 0) * il + o('w' + k, 0) * iw + o('p' + k, 0) * il * iw;
  const mobmod = Math.trunc(o('mobmod', 1)), vtm0 = KBOQ * tnom, vtm = KBOQ * temp;
  const eg = (t: number) => 1.16 - 7.02e-4 * t * t / (t + 1108);
  const ni = 1.45e10 * (tnom / 300.15) * Math.sqrt(tnom / 300.15) * Math.exp(21.5565981 - eg(tnom) / (2 * vtm0));
  const cm3 = (v: number, lim: number) => (v > lim ? v * 1e-6 : v), dt = temp / tnom - 1;
  const nk = get('nch') !== undefined ? 'nch' : get('npeak') !== undefined ? 'npeak' : null;
  let npeak = cm3(nk ? b(nk, 1.7e17) : 1.7e17, 1e20);
  const gam1 = get('gamma1');
  if (!nk && gam1 !== undefined) npeak = 3.021e22 * (gam1 * cox) ** 2;
  const phi = 2 * vtm0 * Math.log(npeak / ni), sqrtPhi = Math.sqrt(phi), xdep0 = Math.sqrt(2 * EPSSI / (Q * npeak * 1e6)) * sqrtPhi, vbm = -Math.abs(b('vbm', -3));
  let k1: number, k2: number;
  if (get('k1') !== undefined || get('k2') !== undefined) { k1 = b('k1', 0.53); k2 = b('k2', -0.0186); } else {
    const nsub = cm3(b('nsub', 6e16), 1e20), vbx = -Math.abs(get('vbx') ?? phi - 7.7348e-4 * npeak * o('xt', 1.55e-7) ** 2);
    const g1 = gam1 ?? 5.753e-12 * Math.sqrt(npeak) / cox, g2 = get('gamma2') ?? 5.753e-12 * Math.sqrt(nsub) / cox;
    k2 = (g1 - g2) * (Math.sqrt(phi - vbx) - sqrtPhi) / (2 * (Math.sqrt(phi * (phi - vbm)) - phi) + vbm);
    k1 = g2 - 2 * k2 * Math.sqrt(phi - vbm);
  }
  let vbsc = -30;
  if (k2 < 0) vbsc = Math.min(Math.max(0.9 * (phi - (0.5 * k1 / k2) ** 2), -30), -3);
  vbsc = Math.min(vbsc, vbm);
  const vk = get('vth0') !== undefined ? 'vth0' : get('vtho') !== undefined ? 'vtho' : null;
  const vfb = get('vfb') ?? (vk ? ty * b(vk, 0) - phi - k1 * sqrtPhi : -1), vth0 = vk ? ty * b(vk, 0) : vfb + phi + k1 * sqrtPhi;
  const k1ox = k1 * tox / toxm, k2ox = k2 * tox / toxm;
  const two = (a: number) => { const e = a > -EXP_T ? Math.exp(a) : MIN_EXP; return e * (1 + 2 * e); };
  const factor1 = Math.sqrt(EPSSI / EPSOX * tox), lt0 = factor1 * Math.sqrt(xdep0), drout = b('drout', 0.56), dsub = get('dsub') !== undefined ? b('dsub', 0) : drout;
  const vbi = vtm0 * Math.log(1e20 * npeak / (ni * ni));
  const dvt0 = b('dvt0', 2.2), dvt1 = b('dvt1', 0.53), dvt0w = b('dvt0w', 0), dvt1w = b('dvt1w', 5.3e6), nlx = b('nlx', 1.74e-7), w0 = b('w0', 2.5e-6), k3 = b('k3', 80), kt1 = b('kt1', -0.11), kt1l = b('kt1l', 0);
  const vfbzb = vth0 - dvt0w * two(-0.5 * dvt1w * weff * leff / lt0) * (vbi - phi) - dvt0 * two(-0.5 * dvt1 * leff / lt0) * (vbi - phi) + k3 * tox * phi / (weff + w0)
    + k1ox * (Math.sqrt(1 + nlx / leff) - 1) * sqrtPhi + (kt1 + kt1l / leff) * dt - phi - k1 * sqrtPhi;
  let u0 = b('u0', pmos ? 0.025 : 0.067);
  if (u0 > 1) u0 /= 1e4;
  const ucd = mobmod === 3 ? [-0.0465, -0.056] : [-0.0465e-9, -0.056e-9], xj = b('xj', 0.15e-6);
  const ov = (k: string, kl: string) => get(k) ?? (o('dlc', 0) > 0 ? Math.max(o('dlc', 0) * cox - o(kl, 0), 0) : 0.6 * xj * cox);
  const cf = get('cf') !== undefined ? b('cf', 0) : 2 * EPSOX / Math.PI * Math.log(1 + 0.4e-6 / tox);
  const nj = o('nj', 1), tj = Math.exp((eg(tnom) / vtm0 - eg(temp) / vtm + o('xti', 3) * Math.log(temp / tnom)) / nj), js = o('js', 1e-4) * tj, jsw = o('jsw', 0) * tj, nvtm = vtm * nj, dtn = temp - tnom;
  const cjsw = o('cjsw', 5e-10), pbsw = o('pbsw', 1), mjsw = o('mjsw', 0.33);
  const cap = [o('cj', 5e-4) * (1 + o('tcj', 0) * dtn), cjsw * (1 + o('tcjsw', 0) * dtn), o('cjswg', cjsw) * (1 + o('tcjswg', 0) * dtn)];
  const jsat = [0, 0], cjb = [[0, 0, 0], [0, 0, 0]], vjm = [0, 0];
  for (const [k, [an, pn]] of ([['as', 'ps'], ['ad', 'pd']] as const).entries()) {
    const a = o(an, 0), p = o(pn, 0);
    jsat[k] = a <= 0 && p <= 0 ? 1e-14 : a * js + p * jsw;
    cjb[k] = p < weff ? [cap[0] * a, 0, cap[2] * p] : [cap[0] * a, cap[1] * (p - weff), cap[2] * weff];
    vjm[k] = v31 ? 0.5 : o('ijth', 0.1) > 0 && jsat[k] > 0 ? nvtm * Math.log(o('ijth', 0.1) / jsat[k] + 1) : Infinity;
  }
  const rsh = o('rsh', 0);
  return {
    leff, weff, lcv, wcv, cox, tox, vtm, tr: temp / tnom, phi, sqrtPhi, phis3: sqrtPhi * phi, xdep0, vbi, cdep0: Math.sqrt(Q * EPSSI * npeak * 1e6 / 2 / phi), ldeb: Math.sqrt(EPSSI * vtm0 / (Q * npeak * 1e6)) / 3,
    litl: Math.sqrt(3 * xj * tox), factor1, vbsc, vfb, vfbzb, vth0, k1, k1ox, k2ox, theta0vb0: two(-0.5 * dsub * leff / lt0), thetaRout: b('pdiblc1', 0.39) * two(-0.5 * drout * leff / lt0) + b('pdiblc2', 0.0086),
    acv: 1 + (b('clc', 0.1e-6) / lcv) ** b('cle', 0.6), u0t: u0 * (temp / tnom) ** b('ute', -1.5), vsatt: b('vsat', 8e4) - b('at', 3.3e4) * dt, rds0: (b('rdsw', 0) + b('prt', 0) * dt) / (weff * 1e6) ** b('wr', 1),
    ua: b('ua', 2.25e-9) + b('ua1', 4.31e-9) * dt, ub: b('ub', 5.87e-19) + b('ub1', -7.61e-18) * dt, uc: b('uc', ucd[0]) + b('uc1', ucd[1]) * dt,
    cgso: (ov('cgso', 'cgsl') + cf) * wcv, cgdo: (ov('cgdo', 'cgdl') + cf) * wcv, cgbo: (get('cgbo') ?? 2 * o('dwc', wint) * cox) * lcv,
    dvt0, dvt1, dvt2: b('dvt2', -0.032), dvt0w, dvt1w, dvt2w: b('dvt2w', -0.032), nlx, w0, k3, k3b: b('k3b', 0), kt1, kt1l, kt2: b('kt2', 0.022), eta0: b('eta0', 0.08), etab: b('etab', -0.07),
    nfactor: b('nfactor', 1), cdsc: b('cdsc', 2.4e-4), cdscb: b('cdscb', 0), cdscd: b('cdscd', 0), cit: b('cit', 0), ngate: cm3(b('ngate', 0), 1e23), voff: b('voff', -0.08), dwg: b('dwg', 0), dwb: b('dwb', 0),
    prwg: b('prwg', 0), prwb: b('prwb', 0), a0: b('a0', 1), ags: b('ags', 0), a1: b('a1', 0), a2: b('a2', 1), b0: b('b0', 0), b1: b('b1', 0), keta: b('keta', -0.047), delta: b('delta', 0.01), pclm: b('pclm', 1.3),
    pdiblcb: b('pdiblcb', 0), pvag: b('pvag', 0), pscbe1: b('pscbe1', 4.24e8), pscbe2: b('pscbe2', 1e-5), alpha0: b('alpha0', 0), alpha1: b('alpha1', 0), beta0: b('beta0', 30), noff: b('noff', 1), voffcv: b('voffcv', 0),
    acde: b('acde', 1) * (npeak / 2e16) ** -0.25, moin: b('moin', 15), cgsl: b('cgsl', 0) * wcv, cgdl: b('cgdl', 0) * wcv, ckappa: b('ckappa', 0.6), xj, mobmod, capmod: Math.trunc(o('capmod', v31 ? 2 : 3)), v31, xpart: o('xpart', 0),
    js: jsat, cjb, vjm, nvtm, rd: rsh * o('nrd', 1), rs: rsh * o('nrs', 1),
    pb: [o('pb', 1) - o('tpb', 0) * dtn, pbsw - o('tpbsw', 0) * dtn, o('pbswg', pbsw) - o('tpbswg', 0) * dtn].map((x) => Math.max(x, 0.01)), mj: [o('mj', 0.5), mjsw, o('mjswg', mjsw)],
  };
}

/** bsim3.rs `eval`: current and charges of the forward device (Vds at or above 0), in the sign of an NMOS */
export function bsim3Eval(s: Bsim3Size, vgs0: number, vds0: number, vbs0: number): Bsim3Out {
  const vgs: D = [vgs0, 1, 0, 0], vds: D = [vds0, 0, 1, 0], vbs: D = [vbs0, 0, 0, 1], leff = s.leff;
  const a0 = sub(vbs, s.vbsc + 0.001);
  let vbse = add(s.vbsc, mul(0.5, add(a0, sqrt(sub(sq(a0), 0.004 * s.vbsc)))));
  if (vbse[0] < vbs[0]) vbse = vbs;
  const fwd = vbse[0] > 0, phis = fwd ? div(s.phi * s.phi, add(s.phi, vbse)) : sub(s.phi, vbse), sqrtPhis = fwd ? div(s.phis3, add(s.phi, mul(0.5, vbse))) : sqrt(phis);
  const xdep = mul(s.xdep0 / s.sqrtPhi, sqrtPhis), sx = mul(s.factor1, sqrt(xdep)), v0 = s.vbi - s.phi, lt1 = mul(sx, above(mul(s.dvt2, vbse))), ltw = mul(sx, above(mul(s.dvt2w, vbse)));
  const two = (a: D): D => { const e = a[0] > -EXP_T ? exp(a) : c(MIN_EXP); return mul(e, add(1, mul(2, e))); };
  const theta0 = two(div(-0.5 * s.dvt1 * leff, lt1)), dw = mul(s.dvt0w * v0, two(div(-0.5 * s.dvt1w * s.weff * leff, ltw)));
  const tk = add(s.k1ox * (Math.sqrt(1 + s.nlx / leff) - 1) * s.sqrtPhi, mul(s.tr - 1, add(s.kt1 + s.kt1l / leff, mul(s.kt2, vbse))));
  let eta = add(s.eta0, mul(s.etab, vbse));
  if (eta[0] < 1e-4) eta = div(sub(2e-4, eta), sub(3, mul(2e4, eta)));
  const vth = sub(add(s.vth0 - s.k1 * s.sqrtPhi, mul(s.k1ox, sqrtPhis), mul(-s.k2ox, vbse), mul(-s.dvt0 * v0, theta0), neg(dw), mul(add(s.k3, mul(s.k3b, vbse)), s.tox * s.phi / (s.weff + s.w0)), tk), mul(eta, s.theta0vb0, vds));
  const n = above(div(add(div(s.nfactor * EPSSI, xdep), mul(add(s.cdsc, mul(s.cdscb, vbse), mul(s.cdscd, vds)), theta0), s.cit), s.cox));
  let vgse = vgs;
  const pf = s.vfb + s.phi;
  if (s.ngate > 1e18 && s.ngate < 1e25 && vgs[0] > pf) {
    const t1 = 1e6 * Q * EPSSI * s.ngate / (s.cox * s.cox), t2 = mul(t1, sub(sqrt(add(1, mul(2 / t1, sub(vgs, pf)))), 1)), t7 = sub(1.07, mul(0.5 / t1, sq(t2)));
    vgse = sub(vgs, sub(1.12, mul(0.5, add(t7, sqrt(add(sq(t7), 0.224))))));
  }
  const vgst = sub(vgse, vth), t10 = mul(2 * s.vtm, n), nvt = div(vgst, t10), ea = div(sub(2 * s.voff, vgst), t10);
  const vgste = nvt[0] > EXP_T ? vgst : ea[0] > EXP_T ? mul(s.vtm * s.cdep0 / s.cox, exp(div(sub(vgst, s.voff), mul(s.vtm, n))))
    : div(mul(t10, ln(add(1, exp(nvt)))), add(1, mul(s.cox / (s.vtm * s.cdep0), t10, exp(ea))));
  const dphis = sub(sqrtPhis, s.sqrtPhi);
  let weff = sub(s.weff, mul(2, add(mul(s.dwg, vgste), mul(s.dwb, dphis))));
  if (weff[0] < 2e-8) weff = div(mul(2e-8, sub(4e-8, weff)), sub(6e-8, mul(2, weff)));
  const tr = add(mul(s.prwg, vgste), mul(s.prwb, dphis)), rds = mul(s.rds0, tr[0] >= -0.9 ? add(1, tr) : div(add(0.8, tr), add(17, mul(20, tr))));
  const t1 = div(0.5 * s.k1ox, sqrtPhis), t5 = div(leff, add(leff, mul(2, sqrt(mul(s.xj, xdep)))));
  const lim = (a: D) => (a[0] < 0.1 ? div(sub(0.2, a), sub(3, mul(20, a))) : a);
  const ab0 = add(1, mul(t1, add(mul(s.a0, t5), s.b0 / (s.weff + s.b1)))), ke = invAbove(mul(s.keta, vbse));
  const abulk = mul(lim(sub(ab0, mul(s.ags * s.a0, t1, t5, t5, t5, vgste))), ke), abulk0 = mul(lim(ab0), ke);
  let mob: D;
  if (s.mobmod === 2) mob = mul(1 / s.tox, vgste, add(s.ua, mul(s.uc, vbse), mul(s.ub / s.tox, vgste))); else {
    const e = mul(1 / s.tox, add(vgste, mul(2, vth)));
    mob = s.mobmod === 3 ? mul(e, add(s.ua, mul(s.ub, e)), add(1, mul(s.uc, vbse))) : mul(e, add(s.ua, mul(s.uc, vbse), mul(s.ub, e)));
  }
  const ueff = div(s.u0t, mob[0] >= -0.8 ? add(1, mob) : div(add(0.6, mob), add(7, mul(10, mob)))), esatl = div(2 * s.vsatt * leff, ueff), wvr = mul(s.vsatt * s.cox, weff, rds);
  let lambda = c(s.a2);
  if (s.a1 > 0) { const t0 = 1 - s.a2, x = sub(t0 - 1e-4, mul(s.a1, vgste)); lambda = sub(1, mul(0.5, add(x, sqrt(add(sq(x), 4e-4 * t0))))); } else if (s.a1 < 0) { const x = add(s.a2 - 1e-4, mul(s.a1, vgste)); lambda = mul(0.5, add(x, sqrt(add(sq(x), 4e-4 * s.a2)))); }
  const vg2 = add(vgste, 2 * s.vtm), abe = mul(abulk, esatl);
  let vdsat: D;
  if (rds[0] === 0 && lambda[0] === 1) vdsat = div(mul(esatl, vg2), add(abe, vg2)); else {
    const t9 = mul(abulk, wvr), t0 = mul(2, abulk, add(t9, -1, div(1, lambda))), x = add(mul(vg2, sub(div(2, lambda), 1)), abe, mul(3, vg2, t9)), t2 = mul(vg2, add(esatl, mul(2, vg2, wvr)));
    vdsat = div(sub(x, sqrt(sub(sq(x), mul(2, t0, t2)))), t0);
  }
  const eff = (vs: D, dl: number): D => {
    const x = sub(sub(vs, vds), dl), e = sub(vs, mul(0.5, add(x, sqrt(add(sq(x), mul(4 * dl, vs))))));
    return vds[0] === 0 ? [0, 0, e[2], 0] : e;
  };
  let vdse = eff(vdsat, s.delta);
  const vasat = div(add(esatl, vdsat, mul(2, wvr, vgste, sub(1, div(mul(0.5, abulk, vdsat), vg2)))), add(div(2, lambda), -1, mul(wvr, abulk)));
  if (vdse[0] > vds[0]) vdse = vds;
  const diff = sub(vds, vdse), t8 = mul(abulk, vdsat);
  const vaclm = s.pclm > 0 && diff[0] > 1e-10 ? mul(leff / (s.pclm * s.litl), div(add(abulk, div(vgste, esatl)), abulk), diff) : c(MAX_EXP);
  const vadibl = s.thetaRout > 0 ? mul(1 / s.thetaRout, sub(vg2, div(mul(vg2, t8), add(vg2, t8))), invAbove(mul(s.pdiblcb, vbse))) : c(MAX_EXP);
  const t9 = mul(s.pvag, div(vgste, esatl)), va = add(vasat, mul(t9[0] > -0.9 ? add(1, t9) : div(add(0.8, t9), add(17, mul(20, t9))), div(mul(vaclm, vadibl), add(vaclm, vadibl))));
  const ivascbe = s.pscbe2 > 0 ? (diff[0] > s.pscbe1 * s.litl / EXP_T ? mul(s.pscbe2 / leff, exp(div(-s.pscbe1 * s.litl, diff))) : c(s.pscbe2 / leff / MAX_EXP)) : c(1 / MAX_EXP);
  const gche = div(mul(s.cox / leff, ueff, weff, vgste, sub(1, div(mul(0.5, abulk, vdse), vg2))), add(1, div(vdse, esatl)));
  const idsa = mul(div(mul(gche, vdse), add(1, mul(gche, rds))), add(1, div(diff, va))), ids = mul(idsa, add(1, mul(diff, ivascbe)));
  const al = s.alpha0 + s.alpha1 * leff;
  const isub = al <= 0 || s.beta0 <= 0 ? c(0) : diff[0] > s.beta0 / EXP_T ? mul(al / leff, diff, exp(div(-s.beta0, diff)), idsa) : mul(al / leff * MIN_EXP, diff, idsa);
  // charges
  const vb = vbse[0] < 0 ? vbse : sub(s.phi, phis), cwl = s.cox * s.wcv * s.lcv, tn = mul(s.vtm * s.noff, n), x = sub(vgst, s.voffcv), r = div(x, tn);
  // VERSION=3.1: a flat-band voltage that follows the threshold
  const vg = r[0] > EXP_T ? x : r[0] < -EXP_T ? mul(tn, Math.log(1 + MIN_EXP)) : mul(tn, ln(add(1, exp(r))));
  const vfb = s.v31 ? sub(sub(vth, s.phi), mul(s.k1ox, sqrtPhis)) : c(s.vfbzb);
  const v3 = add(vfb, -0.02, neg(vgse), vb), vfbe = sub(vfb, mul(0.5, add(v3, sqrt(add(sq(v3), mul(vfb[0] > 0 ? 0.08 : -0.08, vfb))))));
  let cacc = c(cwl);
  if (s.capmod === 3) {
    const t = mul(s.acde / (1e8 * s.tox), sub(sub(vgse, vb), vfb)), tc = mul(s.ldeb, t[0] >= EXP_T ? MAX_EXP : t[0] <= -EXP_T ? MIN_EXP : exp(t)), link = 1e-3 * s.tox, y = sub(s.ldeb - link, tc);
    const cc = div(EPSSI, sub(s.ldeb, mul(0.5, add(y, sqrt(add(sq(y), 4 * link * s.ldeb))))));
    cacc = div(mul(cwl, cc), add(s.cox, cc));
  }
  const qac = mul(cacc, sub(vfbe, vfb)), h = 0.5 * s.k1ox, y = sub(sub(sub(vgse, vfbe), vb), vg);
  const qsub = mul(s.k1ox, cacc, sub(s.k1ox === 0 ? 0 : y[0] < 0 ? add(h, div(y, s.k1ox)) : sqrt(add(h * h, y)), h)), abcv = mul(abulk0, s.acv);
  let vgi = vg, cinv = c(cwl);
  if (s.capmod === 3) {
    const den = s.k1ox <= 0 ? 0.25 * s.moin * s.vtm : s.moin * s.vtm * s.k1ox * s.k1ox, k = s.k1ox <= 0 ? 0.5 * s.sqrtPhi : s.k1ox * s.sqrtPhi;
    vgi = sub(vg, mul(s.vtm, ln(add(1, mul(1 / den, add(2 * k, vg), vg)))));
    const z = mul(4, sub(vth, add(vfb, s.phi))), t = mul(1 / (2e8 * s.tox), add(vg, z[0] >= 0 ? z : 1e-20)), cc = div(EPSSI, div(1.9e-9, add(1, exp(mul(0.7, ln(t))))));
    cinv = div(mul(cwl, cc), add(s.cox, cc));
  }
  const vs = div(vgi, abcv), ve = eff(vs, 0.02), t0 = mul(abcv, ve), t2 = mul(12, add(vgi, mul(-0.5, t0), 1e-20)), t3 = div(mul(t0, ve), t2), qbi = mul(cinv, sub(1, abcv), sub(mul(0.5, ve), t3));
  const qinv = s.capmod === 3 ? mul(cinv, sub(vgi, mul(t0, sub(0.5, div(t0, t2))))) : mul(cinv, add(vg, mul(-0.5, ve), t3));
  let qs: D;
  if (s.xpart > 0.5) qs = neg(mul(cinv, add(mul(0.5, vgi), mul(0.25, t0), div(mul(-0.5, t0, t0), t2)))); else if (s.xpart < 0.5) {
    const t = mul(1 / 12, t2), p = sub(mul(vgi, add(mul(2 / 3, t0, t0), mul(vgi, sub(vgi, mul(4 / 3, t0))))), mul(2 / 15, t0, t0, t0));
    qs = mul(-0.5, div(cinv, mul(t, t)), p);
  } else qs = mul(-0.5, s.capmod === 3 ? qinv : add(qinv, qbi));
  const qg = add(qinv, qac, qsub, s.capmod === 3 ? neg(qbi) : 0), qb = sub(sub(qbi, qac), qsub);
  return { ids, isub, qg, qb, qd: neg(add(qg, qb, qs)), vth: vth[0] };
}

/** bsim3.rs `overlap`: charge and capacitance of a gate edge at voltage `v` */
export function bsim3Overlap(s: Bsim3Size, v: number, c0: number, cl: number): [number, number] {
  if (cl === 0) return [c0 * v, c0];
  const t0 = v + 0.02, t1 = Math.sqrt(t0 * t0 + 0.08), t2 = 0.5 * (t0 - t1), t4 = Math.sqrt(1 - 4 * t2 / s.ckappa);
  return [(c0 + cl) * v - cl * (t2 + 0.5 * s.ckappa * (t4 - 1)), c0 + cl - cl * (1 - 1 / t4) * (0.5 - 0.5 * t0 / t1)];
}

/** bsim3.rs `junction`: junction `k` (0 source, 1 drain) at bulk voltage `v`: current, conductance, charge, capacitance */
export function bsim3Junction(s: Bsim3Size, k: number, v: number, gmin: number): [number, number, number, number] {
  const is = s.js[k], vj = s.vjm[k];
  let i = gmin * v, g = gmin, q = 0, cap = 0;
  if (is > 0) {
    if (v < vj) { const e = Math.exp(v / s.nvtm); i += is * (e - 1); g += is * e / s.nvtm; } else { const e = is * Math.exp(vj / s.nvtm); i += e - is + e / s.nvtm * (v - vj); g += e / s.nvtm; }
  }
  for (let j = 0; j < 3; j++) {
    const c0 = s.cjb[k][j], pb = s.pb[j], m = s.mj[j];
    if (c0 === 0) continue;
    if (v < 0) { const a = 1 - v / pb, y = Math.exp(-m * Math.log(a)); q += pb * c0 * (1 - a * y) / (1 - m); cap += c0 * y; } else { q += v * c0 * (1 + 0.5 * v * m / pb); cap += c0 * (1 + v * m / pb); }
  }
  return [i, g, q, cap];
}
