// Calculators, bug hunt HF (0.7.0): the calculators against outside references worked out here independently of the
// builders' own tests (textbook formulas, the IPC / ASTM / TI documents, a brute force search), the fixes of the hunt
// (crystal error sign, a measurement signal that finds its probe, inputs that made a calculator hang or throw) and
// every measurement of every placed circuit resolving to one of that circuit's probes the way the app looks signals up.
// Run: node --test ui/tests/calc-hunt-hf.test.mjs   (the typing and narrow-window checks are tools/qa/calc-hunt-hf.mjs)
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { CALCS } = await vite.ssrLoadModule('/src/calc/defs/index.ts');
const by = id => CALCS.find(d => d.id === id);
const st = (d, c = {}, v = {}, solve) => ({ v: { ...Object.fromEntries(d.fields.map(f => [f.key, f.value])), ...v }, c: { ...Object.fromEntries((d.choices ?? []).map(x => [x.key, x.value])), ...c }, solve: solve === null ? undefined : (solve ?? d.solveDefault) });
const run = (id, c, v, solve) => { const d = by(id); return d.solve(st(d, c, v, solve)); };
const out = (r, label) => { const x = r.outputs.find(q => q.label.startsWith(label)); assert.ok(x, `output ${label}`); return x.value; };
const near = (a, b, rel, what) => assert.ok(Math.abs(a / b - 1) <= rel, `${what}: ${a} vs ${b}`);
const PI2 = 2 * Math.PI;

test('17 calculators, each with the pieces the window needs', () => {
  assert.equal(CALCS.length, 17);
  for (const d of CALCS) { assert.ok(d.title && d.blurb && d.keywords.length && d.fields.length, d.id); assert.ok(d.fields.every(f => typeof f.value === 'number' && isFinite(f.value)), d.id + ' defaults'); }
});

test('attenuator pads: 10 dB / 50 ohm Pi 96.25 and 71.15, T 25.97 and 35.14 (published), E24 pad 100 / 68 / 100 gives 9.629 dB (nodal analysis by hand)', () => {
  let r = run('atten', { tab: 'PI', e: 'exact' }, { db: 10, z: 50 });
  near(out(r, 'R1'), 96.25, 2e-3, 'pi shunt'); near(out(r, 'R2'), 71.15, 2e-3, 'pi series');
  r = run('atten', { tab: 'T', e: 'exact' }, { db: 10, z: 50 });
  near(out(r, 'R1'), 25.97, 2e-3, 't series'); near(out(r, 'R2'), 35.14, 2e-3, 't shunt');
  r = run('atten', { tab: 'PI', e: 'E24' }, { db: 10, z: 50 });
  near(out(r, 'Attenuation'), 9.62885257, 1e-6, 'E24 pad');
});

test('ladder filters: g values against the part formulas, Chebyshev 0.5 dB values (Matthaei), Butterworth -3.0103 dB at fc', () => {
  const fc = 2.5e6, z = 75, w = PI2 * fc;
  const r = run('filter', { tab: 'low', cfg: 'PI', apx: 'butter', n: '3', e: 'exact' }, { fl: fc, z }, null);
  const [c1, l2, c3] = r.extra.els;
  near(c1.v, 1 / (w * z), 1e-9, 'C1'); near(l2.v, 2 * z / w, 1e-9, 'L2'); near(c3.v, 1 / (w * z), 1e-9, 'C3');
  near(r.extra.f3, fc, 3e-3, '-3 dB point');
  const c = run('filter', { tab: 'low', cfg: 'T', apx: 'cheb', n: '3', e: 'exact' }, { fl: fc, z }, null);
  near(c.extra.els[0].v, 1.5963 * z / w, 3e-4, 'cheb L1'); near(c.extra.els[1].v, 1.0967 / (w * z), 3e-4, 'cheb C2');
});

test('RC and RL first order: fc = 1 / (2 pi R C) = R / (2 pi L), solved for every field', () => {
  near(run('filter', { cfg: 'RC' }, { r: 1000, c: 159.155e-9 }, 'f').v.f, 1000, 1e-5, 'rc f');
  near(run('filter', { cfg: 'RC' }, { r: 1000, f: 1000 }, 'c').v.c, 1 / (PI2 * 1e6), 1e-9, 'rc c');
  near(run('filter', { cfg: 'RC' }, { c: 1e-7, f: 1000 }, 'r').v.r, 1 / (PI2 * 1e-4), 1e-9, 'rc r');
  near(run('filter', { cfg: 'RL' }, { r: 1000, l: 1e-3 }, 'f').v.f, 1000 / (PI2 * 1e-3), 1e-9, 'rl f');
  near(run('filter', { cfg: 'RL' }, { r: 1000, f: 1e5 }, 'l').v.l, 1000 / (PI2 * 1e5), 1e-9, 'rl l');
});

test('LED resistor: 5 V, 2 V, 20 mA is 150 ohm (the datasheet formula), 12 V / three 2 V LEDs is 300 ohm', () => {
  near(out(run('led', { color: 'red', series: 'exact' }, { vs: 5, vf: 2, ift: 0.02, count: 1, i: 0.02 }, 'r'), 'Exact'), 150, 1e-9, '150');
  near(out(run('led', { color: 'red', series: 'exact' }, { vs: 12, vf: 2, ift: 0.02, count: 3, i: 0.02 }, 'r'), 'Exact'), 300, 1e-9, '300');
});

test('555: f = 1 / (ln2 (RA + 2 RB) C), duty (RA + RB) / (RA + 2 RB), monostable 1.1 R C, solve RA and RB', () => {
  let r = run('timer555', { tab: 'astable', diode: 'plain' }, { ra: 1000, rb: 10000, c: 1e-7, vcc: 5 }, null);
  near(out(r, 'Frequency'), 1 / (Math.LN2 * 21000 * 1e-7), 1e-9, 'f'); near(out(r, 'Frequency'), 1.44 / (21000 * 1e-7), 3e-3, 'datasheet 1.44 form');
  near(out(r, 'Duty'), 11000 / 21000 * 100, 1e-9, 'duty');
  r = run('timer555', { tab: 'astable', diode: 'plain' }, { f: 1000, duty: 60, c: 1e-7, vcc: 5 }, 'ra');
  const rb = 0.4e-3 / (Math.LN2 * 1e-7);
  near(out(r, 'RB'), rb, 1e-9, 'rb'); near(out(r, 'RA'), 0.6e-3 / (Math.LN2 * 1e-7) - rb, 1e-9, 'ra');
  near(out(run('timer555', { tab: 'monostable' }, { rm: 10000, c: 1e-7 }, null), 'Pulse'), 1.1e-3, 1e-9, 'mono');
});

test('op-amp stages: -Rf/R1, 1 + Rf/R1, noise gain and the -3 dB point GBW / NG', () => {
  const mk = (tab, v) => run('opamp', { tab, series: 'exact' }, v, null);
  let r = mk('inverting', { r1: 10000, rf: 47000 });
  near(out(r, 'Gain'), -4.7, 1e-12, 'inv'); near(out(r, 'Bandwidth'), 1e6 / 5.7, 1e-12, 'inv bw');
  near(out(mk('noninverting', { r1: 10000, rf: 47000 }), 'Gain'), 5.7, 1e-12, 'noninv');
  r = mk('summing', { r1: 10000, r2: 20000, rf: 100000 });
  near(out(r, 'Gain'), -10, 1e-12, 'sum 1'); near(out(r, 'Gain from'), -5, 1e-12, 'sum 2'); near(out(r, 'Noise'), 1 + 100000 / (10000 * 20000 / 30000), 1e-12, 'noise gain');
});

test('buck and boost (TI SLVA477 / SLVA372): D, L for 30 % ripple, ripple current and boundary with the E12 inductor', () => {
  const v = { vin: 12, vout: 5, iout: 2, fs: 500e3, ripple: 30, eff: 100, dv: 0.02, esr: 0.01 };
  const r = run('buck', { tab: 'buck', rect: 'sync' }, v, 'l');
  near(out(r, 'Duty'), 5 / 12 * 100, 1e-9, 'D'); near(out(r, 'Inductance, exact'), 5 * 7 / (0.6 * 500e3 * 12), 1e-9, 'L');
  const dil = 5 * 7 / (12 * 500e3 * 10e-6);
  near(out(r, 'Inductor ripple'), dil, 1e-9, 'dIL'); near(out(r, 'CCM'), dil / 2, 1e-9, 'boundary'); near(out(r, 'Output capacitor, minimum'), dil / (8 * 500e3 * (0.02 - 0.01 * dil)), 1e-9, 'Cout');
  const b = run('buck', { tab: 'boost', rect: 'sync' }, { vin: 5, vout: 12, iout: 1, fs: 500e3, ripple: 30, eff: 100, dv: 0.05, esr: 0.01 }, 'l');
  near(out(b, 'Duty'), 7 / 12 * 100, 1e-9, 'boost D'); near(out(b, 'Input'), 1 / (1 - 7 / 12), 1e-9, 'boost Iin');
  near(out(b, 'Inductance, exact'), 5 * (7 / 12) / (500e3 * 0.3 * out(b, 'Input')), 1e-9, 'boost L');
});

test('crystal: C1 = C2 = 2 (CL - Cstray), tolerance, pulling, critical gm = 4 ESR (2 pi f)^2 (C0 + CL)^2', () => {
  const r = run('crystal', {}, { cl: 18e-12, cstray: 3e-12, freq: 16e6, ppm: 20, c0: 3e-12, cm: 7e-15, esr: 40 }, 'c1');
  near(out(r, 'C1 = C2'), 30e-12, 1e-9, 'c1'); near(out(r, 'Tolerance'), 320, 1e-9, 'df');
  near(out(r, 'Pulling'), 7e-15 / (2 * (21e-12) ** 2) * 1e-6, 1e-9, 'pulling'); near(out(r, 'gm critical'), 4 * 40 * (PI2 * 16e6) ** 2 * (21e-12) ** 2, 1e-9, 'gm');
});

test('HF crystal: a load capacitance above the crystal CL pulls the frequency down, so the error is negative (f = fs (1 + C1 / (2 (C0 + CL))))', () => {
  const r = run('crystal', {}, { cl: 18e-12, cstray: 3e-12, freq: 16e6, ppm: 20, c0: 3e-12, cm: 7e-15, esr: 40 }, 'c1');
  near(out(r, 'CL with it'), 19.5e-12, 1e-9, 'CL with E12 33 pF');
  const exact = 7e-15 / 2 * (1 / (3e-12 + 19.5e-12) - 1 / (3e-12 + 18e-12)) * 1e6;
  const e = out(r, 'Error with it');
  assert.ok(e < 0, `error ${e} ppm is below the marked frequency`);
  near(e, exact, 0.08, 'against the exact pulling equation');
  assert.match(r.warnings.join(' '), /below its marked frequency/);
});

test('heatsink: Tj = Ta + P (RJC + RCS + RSA), the sink for a Tj limit', () => {
  let r = run('thermal', {}, { p: 10, rjc: 1.5, rcs: 0.5, rsa: 4, ta: 25, tjmax: 125 }, null);
  near(out(r, 'Junction'), 85, 1e-12, 'Tj'); near(out(r, 'Case'), 70, 1e-12, 'Tc'); near(out(r, 'Heatsink Ts'), 65, 1e-12, 'Ts');
  r = run('thermal', {}, { p: 10, rjc: 1.5, rcs: 0.5, ta: 25, tjmax: 125 }, 'rsa');
  near(out(r, 'Heatsink needed'), 8, 1e-12, 'sink');
});

test('trace IPC-2221: A = (I / (k dT^0.44))^(1/0.725), W = A / (1.378 oz); IPC-2152 external (Brooks and Adam): dT = 215.3 I^2 W^-1.15 Th^-1', () => {
  const MIL = 2.54e-5;
  for (const [I, dT, oz, layer] of [[1, 10, 1, 'ext'], [3, 10, 1, 'ext'], [5, 20, 2, 'ext'], [2, 30, 0.5, 'int']]) {
    const r = run('trace', { method: 'ipc2221', layer, oz: String(oz) }, { I, dT, L: 0.1, Ta: 25 }, 'w');
    const k = layer === 'int' ? 0.024 : 0.048;
    near(r.v.w / MIL, (I / (k * dT ** 0.44)) ** (1 / 0.725) / (oz * 1.378), 1e-6, `${I} A`);
  }
  const r = run('trace', { method: 'ipc2152', layer: 'ext', oz: '1', plane: 'none' }, { w: 50 * MIL, dT: 10, L: 0.1, Ta: 25, tb: 1.6e-3 }, 'I');
  // the IPC-2152 board modifier of the 1.6 mm board (area x 24.93 t^-0.755 with t in mil, laminate k 0.25 W/(m K): x 0.9906) turns into a rise factor m^1.15
  const m = 24.929779905 * (1.6e-3 / 25.4e-6) ** -0.75501997929 * (-1.4210148167 * (0.25 / 1.730735) + 1.1958174134);
  near(r.v.I, Math.sqrt(10 / (215.3 * 50 ** -1.15 * 1.378 ** -1 * m ** 1.15)), 1e-9, '2152 current');
});

test('via: finished hole d, plating t: A = pi t (d + t), L = 5.08 h (ln(4h/d) + 1) nH (inches), C = 1.41 er T D1 / (D2 - D1) pF, IPC-2221 current', () => {
  const r = run('via', {}, { d: 0.3e-3, tp: 25e-6, h: 1.6e-3, D1: 0.6e-3, D2: 1.0e-3, er: 4.5, I: 1, dT: 10, Ta: 25, n: 1 }, null);
  const A = Math.PI * 25e-6 * (0.3e-3 + 25e-6);
  near(out(r, 'Thermal resistance'), 1.6e-3 / (385 * A), 5e-3, 'thermal');
  const hIn = 1.6e-3 / 0.0254, dIn = 0.3e-3 / 0.0254;
  near(out(r, 'Inductance'), 5.08 * hIn * (Math.log(4 * hIn / dIn) + 1) * 1e-9, 1e-3, 'L');
  near(out(r, 'Capacitance'), 1.41 * 4.5 * hIn * 0.6 / 0.4 * 1e-12, 1e-3, 'C');
  near(out(r, 'Current per via'), 0.048 * 10 ** 0.44 * (A / (2.54e-5) ** 2) ** 0.725, 1e-3, 'current');
});

test('microstrip: Hammerstad-Jensen Z0 worked out independently (thickness corrected) within 0.2 %, the line delay is sqrt(eeff) / c', () => {
  const ms = (w, h, t, er) => {
    const u = w / h, tt = t / h, du1 = (tt / Math.PI) * Math.log(1 + 4 * Math.E / (tt / (Math.tanh(Math.sqrt(6.517 * u)) ** 2)));
    const ur = u + 0.5 * (1 + 1 / Math.cosh(Math.sqrt(er - 1))) * du1, u1 = u + du1;
    const a = 1 + Math.log((ur ** 4 + (ur / 52) ** 2) / (ur ** 4 + 0.432)) / 49 + Math.log(1 + (ur / 18.1) ** 3) / 18.7, b = 0.564 * ((er - 0.9) / (er + 3)) ** 0.053;
    const eps = (er + 1) / 2 + (er - 1) / 2 * (1 + 10 / ur) ** (-a * b);
    const Z = f => 60 * Math.log((6 + (2 * Math.PI - 6) * Math.exp(-((30.666 / f) ** 0.7528))) / f + Math.sqrt(1 + (2 / f) ** 2));
    return Z(u1) / Math.sqrt(eps * (Z(u1) / Z(ur)) ** 2);
  };
  for (const [w, h, t, er] of [[0.35e-3, 0.2e-3, 35e-6, 4.3], [3e-3, 1.6e-3, 35e-6, 4.5], [0.1e-3, 0.1e-3, 18e-6, 3.4], [1e-3, 0.5e-3, 35e-6, 9.8]]) {
    const r = run('impedance', { type: 'micro' }, { w, h, t, er, zt: 50, len: 0.1 }, null);
    near(out(r, 'Z0'), ms(w, h, t, er), 2e-3, `w ${w} h ${h}`);
    near(out(r, 'Delay per mm') * 1e-12 * 1e3, Math.sqrt(out(r, 'Effective')) / 299792458, 1e-3, 'delay');
  }
});

test('wire: ASTM B258 diameters of AWG, Onderdonk fusing time, copper temperature coefficient', () => {
  const dAwg = n => 0.127e-3 * 92 ** ((36 - n) / 39);
  for (const n of [4, 10, 14, 22, 30]) {
    const r = run('wire', { size: 'awg', cond: 'solid' }, { awg: n, L: 1000, T: 20 }, 'tf');
    near(out(r, 'Cross') * 1e-6, Math.PI * dAwg(n) ** 2 / 4, 3e-3, `area ${n}`);
  }
  const dm = dAwg(22) / 2.54e-5, t = dm ** 4 * Math.log10(1 + (1083 - 25) / (234 + 25)) / (33 * 100 * 100);
  near(out(run('wire', { size: 'awg', cond: 'solid' }, { awg: 22, If: 100, Ta: 25 }, 'tf'), 'Fusing time'), t, 6e-3, 'Onderdonk');
  const hot = out(run('wire', { size: 'awg', cond: 'solid' }, { awg: 22, L: 1, T: 100 }, 'tf'), 'Total res'), cold = out(run('wire', { size: 'awg', cond: 'solid' }, { awg: 22, L: 1, T: 20 }, 'tf'), 'Total res');
  near(hot / cold, 1 + 0.00393 * 80, 1e-9, 'tempco');
});

test('dB: levels and ratios (dBm into 50 ohm, dBu = 0.7746 V, 6.02 dB per voltage doubling, 3.01 dB per power doubling)', () => {
  let r = run('db', { tab: 'level', unit: 'dBm' }, { x: 10, z: 50 }, 'db');
  near(out(r, 'V rms'), Math.sqrt(0.01 * 50), 1e-4, 'Vrms'); near(out(r, 'dBW'), -20, 1e-9, 'dBW'); near(out(r, 'dBu'), 20 * Math.log10(Math.sqrt(0.5) / 0.7745967), 1e-3, 'dBu');
  r = run('db', { tab: 'ratio', rkind: 'voltage' }, { ratio: 2 }, 'db');
  near(out(r, 'Voltage ratio in dB'), 6.0206, 1e-4, 'v'); near(out(r, 'Same ratio taken as power'), 3.0103, 1e-4, 'p');
});

test('divider: the best E24 pair for 3.3 V from 5 V is the brute force best over all pairs, with a load the output follows R2 || RL', () => {
  const m = [1.0, 1.1, 1.2, 1.3, 1.5, 1.6, 1.8, 2.0, 2.2, 2.4, 2.7, 3.0, 3.3, 3.6, 3.9, 4.3, 4.7, 5.1, 5.6, 6.2, 6.8, 7.5, 8.2, 9.1], E = [];
  for (let d = 0; d <= 7; d++) for (const k of m) E.push(k * 10 ** d);
  let best = 1e9; for (const a of E) for (const b of E) best = Math.min(best, Math.abs(5 * b / (a + b) / 3.3 - 1));
  const r = run('divider', { mode: 'pick', e: 'E24', load: 'no' }, { vin: 5, vout: 3.3, rtot: 10000 });
  near(Math.abs(out(r, 'Error')) / 100, best, 1e-2, 'best error');
  const l = run('divider', { mode: 'pick', e: 'E96', load: 'yes' }, { vin: 12, vout: 5, rtot: 20000, rl: 1000 });
  const R1 = out(l, 'R1'), R2 = out(l, 'R2'), q = R2 * 1000 / (R2 + 1000);
  near(out(l, 'Output'), 12 * q / (R1 + q), 1e-9, 'loaded output');
});

test('LC, reactance and time constant', () => {
  for (const tab of ['series', 'parallel']) {
    const l = 3.3e-6, c = 47e-12, rr = tab === 'series' ? 22 : 2200, r = run('lc', { tab }, { l, c, r: rr }, 'f'), f0 = 1 / (PI2 * Math.sqrt(l * c)), z0 = Math.sqrt(l / c), q = tab === 'series' ? z0 / rr : rr / z0;
    near(out(r, 'Resonance'), f0, 1e-9, 'f0'); near(out(r, 'Q'), q, 1e-9, 'Q'); near(out(r, 'Bandwidth'), f0 / q, 1e-9, 'BW');
  }
  near(out(run('reactance', { tab: 'C' }, { f: 1e3, c: 1e-7 }, 'x'), 'Reactance'), 1 / (PI2 * 1e3 * 1e-7), 1e-9, 'XC');
  const t = run('tau', { tab: 'RC' }, { r: 10000, c: 1e-7, pct: 90 }, 't');
  near(out(t, 'Time to'), Math.LN10 * 1e-3, 1e-9, 't90'); near(out(t, 'Rise'), Math.log(9) * 1e-3, 1e-9, 'rise'); near(out(t, 'Settling'), Math.log(50) * 1e-3, 1e-9, 'settle');
});

test('HF wild inputs never hang or throw: zero, negative, huge values in every field of the buck, crystal and wire calculators', () => {
  for (const [id, cs] of [['buck', [{ tab: 'buck' }, { tab: 'boost' }]], ['crystal', [{}]], ['wire', [{ size: 'awg' }, { size: 'mm2' }]]]) {
    const d = by(id);
    for (const c of cs) for (const f of d.fields) for (const x of [0, -1, 1e30, 1e308]) {
      const s = st(d, c, { [f.key]: x });
      let r; try { r = d.solve(s); } catch (e) { assert.fail(`${id} ${f.key}=${x}: ${e.message}`); }
      d.formulas?.(s); d.visuals?.(s, r);
    }
  }
});

test('HF the placed circuits measure signals the app can find: every measurement signal is the label of a probe the same edit adds (V(OUT) finds "V OUT", I(L1) finds "I L1")', () => {
  const find = (labels, sig) => { const n = sig.trim().toLowerCase(), probe = n.replace(/^([vi])\((.+)\)$/, '$1 $2'); return labels.find(l => l.toLowerCase() === n) ?? labels.find(l => l.toLowerCase() === `v(${n})`) ?? labels.find(l => l.toLowerCase() === probe); };
  let checked = 0;
  for (const d of CALCS) {
    const combos = [{}]; for (const ch of d.choices ?? []) for (const o of ch.options) combos.push({ [ch.key]: o.value });
    for (const c of combos) {
      const s = st(d, c), r = d.solve(s), ctx = { selection: [], placeAt: [0, 0] };
      for (const a of d.actions ?? []) {
        if (a.when && !a.when(s, ctx)) continue;
        let ops, open; try { ops = a.ops(s, r, ctx); open = typeof a.open === 'function' ? a.open(s, r, ctx) : a.open; } catch { continue; }
        const labels = ops.filter(o => o.op === 'probe').map(o => o.probe.label);
        for (const m of open?.measurements ?? []) { checked++; assert.ok(find(labels, m.signal), `${d.id}.${a.id} ${JSON.stringify(c)}: signal ${m.signal} has no probe among ${labels.join(', ')}`); }
      }
    }
  }
  assert.ok(checked > 20, `checked ${checked}`);
});

// ---------------------------------------------------------------- round 2
const T = await vite.ssrLoadModule('/src/calc/defs/trace.ts');

test('HF2 every calculator takes degenerate state without throwing: missing, empty and text values, unknown choices, NaN, infinity, 1e308, and says so in a plain warning', () => {
  for (const d of CALCS) {
    const base = st(d);
    for (const bad of [undefined, null, '', 'abc', NaN, Infinity, -Infinity, 0, -1, 1e-300, 1e300, 1e308]) {
      for (const f of d.fields) {
        const s = { ...base, v: { ...base.v, [f.key]: bad } };
        let r; try { r = d.solve(s); } catch (e) { assert.fail(`${d.id}.${f.key}=${String(bad)}: ${e.message}`); }
        assert.ok(Array.isArray(r.outputs), d.id);
        for (const o of r.outputs) assert.ok(!/NaN|Infinity/.test(o.text ?? ''), `${d.id}.${f.key}=${String(bad)}: ${o.label} shows ${o.text}`);
        d.formulas?.(s); d.visuals?.(s, r);
        for (const a of d.actions ?? []) { if (a.when && !a.when(s, { selection: [], placeAt: [0, 0] })) continue; a.ops(s, r, { selection: [], placeAt: [0, 0] }); }
      }
    }
    for (const ch of d.choices ?? []) { const s = { ...base, c: { ...base.c, [ch.key]: 'zzz' } }; d.solve(s); d.visuals?.(s, d.solve(s)); }
    d.solve({ v: {}, c: {}, solve: 'nonsense' });
  }
});

test('HF2 the divider and the LED resistor at a 1e308 supply, and 1e300 LEDs in a string, answer at once (these looped or threw)', () => {
  const t0 = Date.now();
  const a = run('divider', { mode: 'pick' }, { vin: 1e308 }); assert.ok(Array.isArray(a.outputs));
  const b = run('led', {}, { vs: 1e308 }); assert.ok(Array.isArray(b.outputs));
  const c = run('led', {}, { count: 1e300 }); assert.ok(Array.isArray(c.outputs));
  assert.ok(Date.now() - t0 < 5000, 'quick');
});

test('HF2 degenerate values that the calculators cannot work out give a plain warning, not a number that is not a number', () => {
  const r = run('trace', { method: 'ipc2221' }, { I: -1 }, 'w');
  assert.ok(r.warnings.length > 0 && r.outputs.every(o => !/NaN/.test(o.text ?? '')));
  const w = run('wire', { size: 'mm2' }, { area: -1 }, 'tf');
  assert.ok(w.warnings.length > 0);
});

test('HF2 IPC-2152 internal layers follow Brooks and Adam Appendix 6: K 110 / 125 / 130 for 0.5 oz by width, 300 for 3 oz from 50 mil, 200 to 240 for narrow 3 oz, 200 at 1.9 / -1.10 for 1 oz, 300.3 for 2 oz', () => {
  const th = (oz) => oz * 1.378;
  const rise = (I, w, oz) => T.rise2152(I, w, th(oz), true, oz);
  near(rise(2, 100, 3), 300 * 2 ** 1.9 * 100 ** -1.15 * th(3) ** -1.52, 1e-12, '3 oz 100 mil');
  near(rise(2, 5, 3), 200 * 2 ** 1.9 * 5 ** -1.15 * th(3) ** -1.52, 1e-12, '3 oz 5 mil');
  near(rise(2, 10, 3), 225 * 2 ** 1.9 * 10 ** -1.15 * th(3) ** -1.52, 1e-12, '3 oz 10 mil');
  near(rise(2, 150, 0.5), 110 * 2 ** 2 * 150 ** -1.10 * th(0.5) ** -1.52, 1e-12, '0.5 oz 150 mil');
  near(rise(2, 50, 0.5), 125 * 2 ** 2 * 50 ** -1.10 * th(0.5) ** -1.52, 1e-12, '0.5 oz 50 mil');
  near(rise(2, 10, 0.5), 130 * 2 ** 2 * 10 ** -1.10 * th(0.5) ** -1.52, 1e-12, '0.5 oz 10 mil');
  near(rise(2, 40, 1), 200 * 2 ** 1.9 * 40 ** -1.10 * th(1) ** -1.52, 1e-12, '1 oz');
  near(rise(2, 40, 2), 300.3 * 2 ** 2 * 40 ** -1.15 * th(2) ** -1.52, 1e-12, '2 oz');
  for (const oz of [0.5, 3]) for (const I of [0.5, 3, 12]) {
    const w = T.width2152(I, 20, th(oz), true, oz); near(T.rise2152(I, w, th(oz), true, oz), 20, 1e-6, `width solve ${oz} oz ${I} A`);
    near(T.current2152(w, 20, th(oz), true, oz), I, 1e-6, `current solve ${oz} oz ${I} A`);
  }
});

test('HF2 what is an estimate says so: the plane and board thickness factors of IPC-2152 and the differential and buried impedance', () => {
  const t = run('trace', { method: 'ipc2152', layer: 'ext', plane: 'adj' }, {}, 'w');
  assert.match((t.notes ?? []).join(' '), /Estimate/);
  assert.equal((run('trace', { method: 'ipc2152', layer: 'ext', plane: 'none' }, {}, 'w').notes ?? []).length, 0);
  for (const type of ['dmicro', 'dstrip']) assert.match(run('impedance', { type }, { zt: 100 }, 'w').warnings.join(' '), /Estimate/);
  assert.match(run('impedance', { type: 'emb' }, {}, 'w').warnings.join(' '), /Estimate/);
});

test('HF2 differential impedance: the engine tline_diff model (Kirschning-Jansen microstrip, Cohn stripline), Zdiff = 2 Zodd, values of bspice tline-calc', () => {
  const m = run('impedance', { type: 'dmicro' }, { w: 0.15e-3, h: 0.2e-3, t: 35e-6, er: 4.3, s: 0.15e-3, zt: 100 }, null);
  near(out(m, 'Differential'), 116.21213903409871, 1e-4, 'microstrip pair');
  near(out(m, 'Odd mode'), 58.106069517049356, 1e-4, 'microstrip odd mode');
  const s = run('impedance', { type: 'dstrip' }, { w: 0.1e-3, h: 0.2e-3, t: 35e-6, er: 4.3, s: 0.15e-3, zt: 100 }, null);
  near(out(s, 'Differential'), 97.06482794796891, 1e-4, 'stripline pair');
});

test('HF2 placing a calculator circuit again renames part ids and nets, and every measurement still finds its probe (V(OUT2) -> "V OUT2", I(L_PS2) -> "I L_PS2"), up to four copies', async () => {
  const { applyOp, emptyDoc } = await vite.ssrLoadModule('/src/editor/docops.ts');
  const P = await vite.ssrLoadModule('/src/calc/prep.ts');
  const find = (labels, sig) => { const n = sig.trim().toLowerCase(), probe = n.replace(/^([vi])\((.+)\)$/, '$1 $2'); return labels.find(l => l.toLowerCase() === n) ?? labels.find(l => l.toLowerCase() === probe); };
  let checked = 0;
  for (const d of CALCS) {
    const s = st(d), r = d.solve(s), ctx = { selection: [], placeAt: [0, 0], measured: {} };
    for (const a of d.actions ?? []) {
      if (a.when && !a.when(s, ctx)) continue;
      let doc = emptyDoc('t');
      for (let k = 0; k < 4; k++) {
        const p = P.prepare(doc, d, a, s, r, ctx, [-40, -30, 40, 30]);
        if (!p.ops.length) break;
        const labels = p.ops.filter(o => o.op === 'probe').map(o => o.probe.label);
        for (const m of p.open?.measurements ?? []) { checked++; assert.ok(find(labels, m.signal), `${d.id}.${a.id} copy ${k + 1}: ${m.signal} not in ${labels.join(', ')}`); }
        const ids = new Set(doc.parts.map(x => x.id));
        for (const id of p.added) assert.ok(!ids.has(id), `${d.id}.${a.id} copy ${k + 1}: id ${id} already there`);
        for (const o of p.ops) doc = applyOp(doc, o).doc;
      }
    }
  }
  assert.ok(checked > 30, `checked ${checked}`);
});
