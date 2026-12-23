// The analog Advanced views (0.8.1): op-amp gain stage, filter, voltage divider and attenuator pads, the models of
// ui/src/calc/adv/<id>/model.ts against outside references (filter coefficient tables of TI SLOA049 and Williams and
// Taylor, ADI MT-049 noise, TI SBOA418 isolation resistor, a brute force over every E96 pair, the pad tables of
// Reference Data for Radio Engineers and the minimum-loss pad formula), and every circuit the views place: drawn with
// 0 faults (bspice app check-drawing) and simulated headless (bspice ac / op / noise / loopgain, BSPICE_PORT=1), the
// simulated value matching the calculator within the stated tolerance.
// Run: node --test ui/tests/calc-adv-analog.test.mjs
// The simulator: BSPICE=<path>, else D:/BetterSPICETest/bspice.exe, else the tree's target/release build.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const L = await vite.ssrLoadModule('/src/calc/adv/analog-lib.ts');
const OA_KT4 = L.KT4;
const AT = await vite.ssrLoadModule('/src/calc/adv/atten/model.ts');
const ATP = await vite.ssrLoadModule('/src/calc/adv/atten/place.ts');
const DV = await vite.ssrLoadModule('/src/calc/adv/divider/model.ts');
const DVP = await vite.ssrLoadModule('/src/calc/adv/divider/place.ts');
const N = await vite.ssrLoadModule('/src/calc/lib/num.ts');
const FL = await vite.ssrLoadModule('/src/calc/adv/filter/model.ts');
const FLP = await vite.ssrLoadModule('/src/calc/adv/filter/place.ts');
const OA = await vite.ssrLoadModule('/src/calc/adv/opamp/model.ts');
const OAP = await vite.ssrLoadModule('/src/calc/adv/opamp/place.ts');
const OAD = await vite.ssrLoadModule('/src/calc/adv/opamp/data.ts');
const OAS = await vite.ssrLoadModule('/src/calc/adv/opamp/data-sample.ts');
const { applyOp, emptyDoc } = await vite.ssrLoadModule('/src/editor/docops.ts');

/* ---------- the simulator ---------- */
const exeCandidates = [process.env.BSPICE, 'D:/BetterSPICETest/bspice.exe', path.join(here, '..', '..', 'target', 'release', 'bspice.exe')].filter(Boolean);
// a bspice built into a target folder outside the repo does not find vendor/ngspice by itself: point it at the repo's copy
const NGS = path.join(here, '..', '..', 'vendor', 'ngspice', 'bin');
// and at the model library: BSPICE_MODELS, else the bspice_models line of the git-ignored local-tests.txt (as run_tier.py does)
const LIB = process.env.BSPICE_MODELS || (() => { try { return (/^bspice_models\s*=\s*(.+)$/m.exec(fs.readFileSync(path.join(here, '..', '..', 'local-tests.txt'), 'utf8'))?.[1] ?? '').trim(); } catch { return ''; } })();
const env = { ...process.env, BSPICE_PORT: '1', ...(!process.env.BSPICE_NGSPICE && fs.existsSync(NGS) ? { BSPICE_NGSPICE: NGS } : {}), ...(LIB && fs.existsSync(LIB) ? { BSPICE_MODELS: LIB } : {}) };
const EXE = exeCandidates.find(p => { try { return fs.existsSync(p) && /check-drawing/.test(execFileSync(p, ['app', 'help'], { env, encoding: 'utf8', timeout: 20000, stdio: ['ignore', 'pipe', 'pipe'] })); } catch { return false; } });
const work = fs.mkdtempSync(path.join(process.env.CALC_TEST_TMP || (fs.existsSync('D:/BetterSPICE-temp') ? 'D:/BetterSPICE-temp' : os.tmpdir()), 'calc-adv-analog-'));
after(() => fs.rmSync(work, { recursive: true, force: true }));
const run = args => { try { return execFileSync(EXE, args, { env, encoding: 'utf8', timeout: 30000, stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1 << 28 }); } catch (e) { return (e.stdout || '') + (e.stderr || ''); } };
const json = txt => { const i = txt.indexOf('{'); if (i < 0) throw new Error('no JSON: ' + txt.slice(0, 400)); return JSON.parse(txt.slice(i)); };
const sim = { skip: EXE ? false : 'no bspice with check-drawing (set BSPICE)' };
const save = (doc, name) => { const p = path.join(work, name + '.bsc'); fs.writeFileSync(p, JSON.stringify(doc)); return p; };
const build = (ops, name) => { let doc = emptyDoc(name); for (const o of ops) doc = applyOp(doc, o).doc; return doc; };
function drawing(doc, name) {
  const p = save(doc, name + '.check');
  return JSON.parse(run(['app', '--file', p, 'check-drawing']));
}
function noFaults(doc, name) { const c = drawing(doc, name); assert.equal(c.faults, 0, name + ' ' + JSON.stringify(c.lines)); }
/** AC run of a placed circuit: the gain in dB of each signal at f (log interpolation) */
function acAt(file, source, f, signals, span = 10) {
  const o = json(run(['ac', file, '--source', source, '--fstart', String(f / span), '--fstop', String(f * span), '--ppd', '200', '--out', 'json']));
  const at = name => { const s = o.series.find(x => x.name === name); assert.ok(s, `${name} in ${o.series.map(x => x.name)}`); const F = o.f, m = s.mag_db; let k = F.findIndex(x => x >= f); if (k <= 0) k = 1; const u = Math.log(f / F[k - 1]) / Math.log(F[k] / F[k - 1]); return m[k - 1] + u * (m[k] - m[k - 1]); };
  return Object.fromEntries(signals.map(s => [s, at(s)]));
}
/** warning text with plain spaces (the app's eng() keeps a number and its unit together with a narrow space) */
const plain = t => t.replace(/[   ⁠]+/g, m => (/⁠/.test(m) && m.length === 1 ? '' : ' ')).replace(/⁠/g, '');
/** a node voltage from `bspice op` JSON */
function opV(o, net) { const i = o.net_names.indexOf(net); assert.ok(i >= 0, `${net} in ${o.net_names}`); return o.node_v[i]; }
const near = (a, b, rel, what) => assert.ok(Math.abs(a / b - 1) <= rel, `${what}: ${a} vs ${b} (${((a / b - 1) * 100).toFixed(4)} %)`);
const close = (a, b, abs, what) => assert.ok(Math.abs(a - b) <= abs, `${what}: ${a} vs ${b} (diff ${(a - b).toPrecision(4)}, allowed ${abs})`);

/* ================================================================ shared library */
test('nodal solver: a resistive divider and an RC low pass at its corner', () => {
  const v = L.mna(2, [['V', 1, 0, [10, 0]], ['Y', 1, 2, L.Gy(3e3)], ['Y', 2, 0, L.Gy(1e3)]]);
  close(v[2][0], 2.5, 1e-12, 'divider');
  const f = 1 / (2 * Math.PI * 1e3 * 1e-6), w = L.mna(2, [['V', 1, 0, [1, 0]], ['Y', 1, 2, L.Gy(1e3)], ['Y', 2, 0, L.Cy(1e-6, f)]]);
  close(L.cx.abs(w[2]), Math.SQRT1_2, 1e-12, '|H| at fc');
  close(L.cx.arg(w[2]) * 180 / Math.PI, -45, 1e-9, 'phase at fc');
});
test('E series: nearest, the two neighbours and the next value up (IEC 60063)', () => {
  assert.equal(L.nearestS(4.6e3, 'E24'), 4.7e3);
  assert.equal(L.nearestS(13.9e3, 'E96'), 14e3);
  assert.deepEqual(L.aroundS(52e3, 'E96'), [51.1e3, 52.3e3]);
  assert.equal(L.upS(2.3e-9, 'E6'), 3.3e-9);
  assert.equal(L.nearestS(7e-9, 'E6'), 6.8e-9);
});

/* ================================================================ attenuator pads */
const atSt = over => ({ ...AT.defaults(), ...over });
test('pads: 10 dB / 50 Ω Pi 96.25 / 71.15 and T 25.97 / 35.14 (published tables), bridged T 23.12 / 108.1 (ITT)', () => {
  const pi = AT.atExact('pi', 10, 50, 50), t = AT.atExact('t', 10, 50, 50), bt = AT.atExact('bt', 10, 50, 50);
  near(pi.vals[0], 96.25, 2e-4, 'Pi shunt'); near(pi.vals[1], 71.15, 2e-4, 'Pi series'); near(pi.vals[2], 96.25, 2e-4, 'Pi shunt out');
  near(t.vals[0], 25.97, 2e-4, 'T series'); near(t.vals[1], 35.14, 2e-4, 'T shunt');
  near(bt.vals[2], 23.12, 2e-4, 'bridged T shunt'); near(bt.vals[3], 108.1, 1e-3, 'bridged T bridge');
  // the exact pads give the asked loss with both ports matched
  for (const topo of ['pi', 't', 'bt']) {
    const r = AT.atSolve(atSt({ topo, series: 'exact' }));
    close(r.fw.att, 10, 1e-9, topo + ' attenuation'); assert.ok(r.fw.rl > 100 && r.rv.rl > 100, topo + ' match');
  }
});
test('pads: minimum-loss L 75 → 50 Ω is 43.30 / 86.60 Ω with 5.72 dB (Lmin = 20 log(√ρ + √(ρ − 1)))', () => {
  const r = AT.atSolve(atSt({ topo: 'L', z1: 75, z2: 50, series: 'exact' }));
  near(r.vals[0], 43.30, 2e-4, 'series'); near(r.vals[1], 86.60, 2e-4, 'shunt');
  close(r.ex.lmin, 5.72, 0.005, 'minimum loss'); close(r.fw.att, r.ex.lmin, 1e-9, 'its attenuation');
  assert.ok(r.fw.rl > 100 && r.rv.rl > 100, 'matched both ways');
});
test('pads: unequal Pi and T give the asked loss with both ports matched; below the minimum loss they cannot be built', () => {
  for (const topo of ['pi', 't']) {
    const r = AT.atSolve(atSt({ topo, z1: 75, z2: 50, db: 12, series: 'exact' }));
    close(r.fw.att, 12, 1e-9, topo); assert.ok(r.fw.rl > 100 && r.rv.rl > 100, topo + ' match');
    const b = AT.atSolve(atSt({ topo, z1: 75, z2: 50, db: 3 }));
    assert.ok(b.bad, topo + ' 3 dB between 75 and 50 Ω'); assert.match(plain(AT.atWhyBad(b)), /Minimum loss between 75 Ω and 50 Ω is 5\.72 dB/);
  }
});
test('pads: E24 Pi at 10 dB gives 9.629 dB and V(OUT) −15.649 dB (the app\'s proven Simple values)', () => {
  const r = AT.atSolve(atSt({}));
  assert.deepEqual(r.vals, [100, 68, 100]);
  close(r.fw.att, 9.629, 5e-4, 'attenuation'); close(AT.voutGainDb(r), -15.649, 5e-4, 'V(OUT)');
});
test('pads: power per resistor from the node voltages (V²/R), checked by hand at 20 dBm into the exact 10 dB Pi pad', () => {
  // 100 mW available from 50 Ω: Vs = √(4 Z P) = 4.472 V rms, Vin = 2.236 V (matched), Vout = Vin / √10 = 0.7071 V
  const r = AT.atSolve(atSt({ series: 'exact', pin: 20 })), [p1, p2, p3] = r.cases[0][1].pw, vin = Math.sqrt(0.1 * 50), vo = vin / Math.sqrt(10);
  near(p1, vin ** 2 / r.vals[0], 1e-9, 'R1 shunt (in), matched'); near(p2, (vin - vo) ** 2 / r.vals[1], 1e-9, 'R2 series'); near(p3, vo ** 2 / r.vals[2], 1e-9, 'R3 shunt (out)');
  near(p1 + p2 + p3, 0.1 - 0.01, 1e-9, 'dissipated = in − out');
  // the open load puts the most into R1 (62.9 mW): with the ×2 margin that is over 0805 (125 mW), so 1206
  assert.equal(r.cases.map(c => c[1].pw[0]).indexOf(r.worstP[0]), 1, 'R1 worst with the load open');
  assert.deepEqual(r.need.map(AT.pkgFor), ['1206', '0805', '0805']);
  assert.ok(AT.atSolve(atSt({})).need.every(n => n <= AT.PADPKG['0603'].p), '17 dBm in 0603');
});
test('pads: a matched pad adds twice its loss to the load return loss: 10 dB load RL shows 30 dB through the exact 10 dB pad, 28.5 dB with E24 parts', () => {
  for (const sg of ['isoHi', 'isoLo']) close(AT.atSolve(atSt({ series: 'exact' }))[sg][19][1], 30, 1e-6, sg + ' exact');
  const r = AT.atSolve(atSt({}));
  close(r.isoHi[r.LR.indexOf(10)][1], 28.45, 0.01, 'E24, load above Z');
});
test('pads: placed Pi, T 75 → 50, bridged T and L pads draw with 0 faults, and AC gives V(OUT) within 0.02 dB and V(IN) within 0.05 dB', { ...sim }, () => {
  for (const [name, over] of [['pi-e24', {}], ['t-75-50', { topo: 't', z1: 75, z2: 50, db: 12, series: 'E96' }], ['bt', { topo: 'bt', db: 6, series: 'E96' }], ['l-75-50', { topo: 'L', z1: 75, z2: 50, series: 'E96' }], ['l-50-75', { topo: 'L', z1: 50, z2: 75, series: 'E96' }]]) {
    const r = AT.atSolve(atSt(over)), doc = build(ATP.placeOps(r, [10, 10]), 'pad ' + name);
    noFaults(doc, 'pad-' + name);
    const open = ATP.placeOpen(r), g = acAt(save(doc, 'pad-' + name), 'V_PAD', 1000, ['V(OUT)', 'V(IN)']);
    const [mo, mi] = open.measurements;
    if (process.env.SHOW) console.log(name, g, AT.voutGainDb(r), AT.vinGainDb(r));
    close(g['V(OUT)'], AT.voutGainDb(r), 0.02, name + ' V(OUT)'); assert.ok(g['V(OUT)'] >= mo.min && g['V(OUT)'] <= mo.max, name + ' within the placed limits');
    close(g['V(IN)'], AT.vinGainDb(r), 0.05, name + ' V(IN)'); assert.ok(g['V(IN)'] >= mi.min && g['V(IN)'] <= mi.max);
  }
});

/* ================================================================ voltage divider */
const dvSt = over => ({ ...DV.defaults(), ...over });
test('divider: the best E96 pair for 2.5 V from 12 V is 52.3k / 13.7k at −0.364 %, the same as a brute force over every E96 pair', () => {
  const r = DV.dvSolve(dvSt({ load: 'none' }));
  assert.deepEqual([r.r1, r.r2], [52.3e3, 13.7e3]);
  close(r.pairs[0].err * 100, -0.364, 5e-4, 'error %');
  const all = N.seriesValues('E96', 1e3, 1e6);
  let best = Infinity;
  for (const a of all) for (const b of all) { const e = Math.abs(12 * b / (a + b) / 2.5 - 1); if (e < best) best = e; }
  close(Math.abs(r.pairs[0].err), best, 1e-12, 'no E96 pair does better');
});
test('divider: worst case of two discrete parts is the 2⁴ corner closed form, a network uses the ratio tolerance and tracking', () => {
  const o = dvSt({ load: 'none', mode: 'typed', r1: 52.3e3, r2: 13.7e3, tol: 0.1, tcr: 25, tmax: 85, tmin: -40 }), r = DV.dvSolve(o);
  const t = 1e-3, hi25 = 13.7e3 * (1 + t) / (52.3e3 * (1 - t) + 13.7e3 * (1 + t));
  near(r.c25[1], hi25, 1e-12, 'high corner at 25 °C');
  // at -40 °C: ΔT = -65 K, worst TCR 25 ppm each way
  const tc = 25e-6 * 65, hiCold = 13.7e3 * (1 + t) * (1 + tc) / (52.3e3 * (1 - t) * (1 - tc) + 13.7e3 * (1 + t) * (1 + tc));
  near(r.kHi, hiCold, 1e-12, 'worst high over temperature');
  const n = DV.dvSolve({ ...o, trk: 'network', tol: 0.05, trkppm: 5 });
  near(n.c25[1], 13.7e3 * 1.0005 / (52.3e3 + 13.7e3 * 1.0005), 1e-12, 'network ratio tolerance');
});
test('divider: ADC sampling (Microchip): Rth max = tacq / (Cs (N+1) ln 2) − Rsw, and at that Rth the sample is ½ LSB short of full scale', () => {
  const o = dvSt({ cf: 0, vinNom: 12, voutT: 3.3 });
  const r = DV.dvSolve(o);
  near(r.rthMax, 1.5e-6 / (5e-12 * 13 * Math.LN2) - 1e3, 1e-12, 'Rth max');
  near(DV.sampErr(o, r.rthMax, 3.3), 3.3 / 2 ** 13, 1e-9, 'error at Rth max');
});
test('divider: charge sharing with Cf reduces to the average-current error Rth·Cs·fs·V when Rth·Cf ≫ 1/fs, whatever Cf is', () => {
  // Rth·Cf·fs = 10 with 100 nF (within 5.1 %, the report's figure) and 100 with 1 µF (within 0.6 %): the error stays put
  for (const [cf, tol] of [[100e-9, 0.051], [1e-6, 0.006]]) {
    const o = dvSt({ cf }), rth = 10e3, V = 2.5;
    near(DV.sampErr(o, rth, V), rth * 5e-12 * 10e3 * V, tol, 'Cf ' + cf);
  }
});
test('divider: thick-film power derating, full to 70 °C and zero at 155 °C, and the surge clamp current (Vth − Vclamp) / Rth', () => {
  close(DV.derate(70), 1, 1e-12, '70 °C'); close(DV.derate(85), 70 / 85, 1e-12, '85 °C'); close(DV.derate(155), 0, 1e-12, '155 °C');
  const r = DV.dvSolve(dvSt({}));
  near(r.clampI, (36 * r.kHi - 3.6) / r.rth, 1e-12, 'clamp current');
});
test('divider: placed with no load, a load resistor and the ADC pin (Cf, leakage) draws with 0 faults, and the operating point gives V(OUT) within 0.1 %', { ...sim }, () => {
  for (const [name, over] of [['none', { load: 'none' }], ['res', { load: 'res', rl: 100e3 }], ['adc', {}], ['adc-typed', { mode: 'typed', r1: 470e3, r2: 100e3, ileak: 1e-6 }]]) {
    const r = DV.dvSolve(dvSt(over)), doc = build(DVP.placeOps(r, [10, 10]), 'div ' + name);
    noFaults(doc, 'div-' + name);
    const o = json(run(['op', save(doc, 'div-' + name)])), m = DVP.placeOpen(r).measurements[0];
    const v = opV(o, 'OUT');
    if (process.env.SHOW) console.log(name, v, DV.vOutPlaced(r));
    near(v, DV.vOutPlaced(r), 1e-3, name); assert.ok(v >= m.min && v <= m.max, name + ' within the placed limits');
  }
});

/* ================================================================ active filter */
const flSt = over => ({ ...FL.defaults(), ...over });
const qs = (apx, n, extra = {}) => FL.sections(FL.normPoles({ apx, ripple: 0.5, cnorm: 'edge', ...extra }, n));
test('filter: section Q and frequency scaling against the TI SLOA049 tables (Butterworth, Bessel, Chebyshev 0.5 dB)', () => {
  const b4 = qs('butter', 4).map(x => x.q); close(b4[0], 0.5412, 1e-4, 'Butterworth 4, Q1'); close(b4[1], 1.3066, 1e-4, 'Butterworth 4, Q2');
  const be2 = qs('bessel', 2)[0]; close(be2.w, 1.2720, 1e-4, 'Bessel 2 FSF'); close(be2.q, 0.5774, 1e-4, 'Bessel 2 Q');
  const be4 = qs('bessel', 4); close(be4[0].w, 1.4302, 1e-4, 'Bessel 4 FSF1'); close(be4[0].q, 0.5219, 1e-4, 'Bessel 4 Q1'); close(be4[1].w, 1.6034, 1e-4, 'Bessel 4 FSF2'); close(be4[1].q, 0.8055, 1e-4, 'Bessel 4 Q2');
  close(qs('cheb', 2)[0].q, 0.8637, 1e-4, 'Chebyshev 0.5 dB, 2'); const c4 = qs('cheb', 4); close(c4[0].q, 0.7051, 1e-4, 'Chebyshev 4 Q1'); close(c4[1].q, 2.9406, 1e-4, 'Chebyshev 4 Q2');
  // a 5th-order Butterworth: a real pole at fc and Q 0.618 / 1.618 (Williams and Taylor)
  const b5 = qs('butter', 5); assert.equal(b5[0].ord, 1); close(b5[1].q, 0.618, 1e-3, 'B5 Q1'); close(b5[2].q, 1.618, 1e-3, 'B5 Q2');
});
test('filter: the rounded 4th-order Butterworth at 1 kHz: −3 dB within 1 %, 10.8 % step overshoot, DC group delay 2.613 / ωc', () => {
  const r = FL.flSolve(flSt({}));
  near(r.f3c, 1000, 0.01, 'f3 with E12 C and E96 R');
  close(r.os, 0.108, 0.003, 'overshoot');
  near(r.gdel[0][1], 2.6131 / (2 * Math.PI * 1000), 0.01, 'group delay at DC');
  // each section's parts give its f0 and Q (SLOA049 Sallen-Key equations) within the rounding
  for (const s of r.st) { near(s.act.f0, s.f0, 0.02, 'f0'); near(s.act.q, s.q, 0.03, 'Q'); }
});
test('filter: stopband order per family against the closed forms: 30 dB at 3 fc needs Butterworth 4, Chebyshev 0.5 dB 3, Bessel 6', () => {
  const r = FL.flSolve(flSt({}));
  const nb = Math.ceil(Math.log10(10 ** 3 - 1) / (2 * Math.log10(3))), nc = Math.ceil(Math.acosh(Math.sqrt((10 ** 3 - 1) / (10 ** 0.05 - 1))) / Math.acosh(3));
  assert.deepEqual(r.orders.map(x => x.n), [nb, 6, nc]);
  assert.deepEqual([nb, nc], [4, 3]);
});
test("filter: GBW the Q 1.31 section needs (0.2 dB from its ideal) is near AB-034's 100 Q³ f0", () => {
  const r = FL.flSolve(flSt({})), s = r.st[1];
  near(r.gbwNeed[1], 100 * s.q ** 3 * s.f0, 0.1, 'GBW need');
});
test('filter: MFB sections give their gain and the parts reproduce f0 and Q (SLOA049 MFB equations), high pass too', () => {
  for (const pass of ['low', 'high']) {
    const r = FL.flSolve(flSt({ topo: 'mfb', pass, gain: 2, n: 4, fstop: pass === 'low' ? 3e3 : 300 }));
    close(r.Kt, 2, 1e-12, pass + ' gain');
    for (const s of r.st) { near(s.act.f0, s.f0, 0.03, pass + ' f0'); near(s.act.q, s.q, 0.04, pass + ' Q'); }
  }
});
test("filter: placed chains (Sallen-Key and MFB, low and high pass, odd orders) draw with 0 faults and the AC run matches the calculator's real-op-amp response", { ...sim }, () => {
  const cases = [['sk-lp4', {}], ['sk-lp3', { n: 3 }], ['sk-hp3', { pass: 'high', n: 3, fstop: 300 }], ['mfb-lp3', { topo: 'mfb', n: 3, gain: 2 }], ['mfb-hp5', { pass: 'high', topo: 'mfb', n: 5, gain: 2, fstop: 300 }], ['mfb-lp2-cheb', { topo: 'mfb', apx: 'cheb', n: 2 }], ['sk-hp2-bessel', { pass: 'high', apx: 'bessel', n: 2, fstop: 300 }]];
  for (const [name, over] of cases) {
    const r = FL.flSolve(flSt(over)), doc = build(FLP.placeOps(r, [10, 10]), 'filter ' + name);
    noFaults(doc, 'fl-' + name);
    const file = save(doc, 'fl-' + name), v = FL.flVerifyPoints(r);
    for (const [f, want, tol] of [[v.fRef, v.gRef, 0.02], [v.f3, v.g3, 0.05], [v.fStop, v.gStop, 0.1]]) {
      const g = acAt(file, 'V_FL', f, ['V(OUT)'], 1.5)['V(OUT)'];
      if (process.env.SHOW) console.log(name, f.toPrecision(5), g.toFixed(4), want.toFixed(4));
      close(g, want, tol, `${name} at ${f.toPrecision(4)} Hz`);
    }
  }
});

/* ================================================================ op-amp gain stage */
const oaSt = over => ({ ...OA.defaults(), ...over });
// a single-pole op-amp with no load effects: the textbook stage
const ideal = { pm: 90, cin: 0, cl: 0, cf: 0, ro: 1e-3, rl: 1e9, rs: 0, a0db: 140, fce: 0, inn: 0 };
test('op-amp: single-pole gain-10 stage, −3 dB at GBW / NG, the step reaches 63 % at 1 / (2π f3)', () => {
  const r = OA.oaSolve(oaSt({ ...ideal, rsrc: 'typed', r1: 1e3, rf: 9e3 }));
  close(r.ng, 10, 1e-12, 'noise gain'); near(r.f3, 10e6 / 10, 1e-4, '−3 dB');
  const s = r.stepS, v0 = r.stS.v0, vf = r.stS.vf, tau = 1 / (2 * Math.PI * r.f3);
  const k = s.findIndex(p => p[0] >= tau), a = s[k - 1], b = s[k], v = a[1] + (b[1] - a[1]) * (tau - a[0]) / (b[0] - a[0]);
  close((v - v0) / (vf - v0), 1 - Math.exp(-1), 0.006, 'fraction of the step at τ');
});
test('op-amp: en and R1 noise through the nodal transfer against ADI MT-049 (en·NG and √(4kTR1)·Rf/R1 over the single-pole band)', () => {
  const o = oaSt({ ...ideal, rsrc: 'typed', r1: 1e3, rf: 9e3, band: 'full', fL: 1e-3, en: 10e-9 }), r = OA.oaSolve(o);
  const band = r.f3 * Math.atan(r.fH / r.f3);   // ∫ df / (1 + (f/f3)²) from 0 to fH
  near(r.tot.en, 10e-9 * 10 * Math.sqrt(band), 0.003, 'en at the output');
  near(r.tot.r1, Math.sqrt(OA_KT4 * 1e3) * 9 * Math.sqrt(band), 0.003, 'R1 thermal');
  near(r.tot.en, 10e-9 * 10 * Math.sqrt(1.57 * r.f3), 0.015, 'MT-049 brick-wall form (the band ends at 50 f3)');
});
test('op-amp: a two-pole unity buffer (PM 60°) overshoots as ζ = ½ √(p2/ωt) gives (6.4 %)', () => {
  const r = OA.oaSolve(oaSt({ ...ideal, pm: 60, mode: 'noninv', rsrc: 'typed', r1: 1e12, rf: 1e-3, gain: 1 }));
  const z = 0.5 * Math.sqrt(Math.tan(60 * Math.PI / 180)), os = Math.exp(-Math.PI * z / Math.sqrt(1 - z * z));
  close(os, 0.064, 0.001, 'analytic'); close(r.stS.os, os, 0.006, 'overshoot of the small step');
});
test('op-amp: isolation resistor, TI SBOA418 start value and the bisection that gives the target phase margin with 10 nF', () => {
  const o = oaSt({ mode: 'noninv', gain: 1.5, cl: 10e-9 }), r = OA.oaSolve(o);
  assert.ok(r.lp.pm < 5, `gain 1.5 into 10 nF is at the edge of oscillation: PM ${r.lp.pm}`);
  near(r.riso0, (Math.sqrt(1 + 8 * Math.PI * o.ro * o.cl * o.gbw) - 1) / (4 * Math.PI * o.cl * o.gbw), 1e-12, 'SBOA418 formula');
  const w = OA.oaSolve({ ...o, riso: r.risoNeed });
  close(w.lp.pm, r.pmTarget, 0.5, 'PM with the Riso found'); near(r.risoNeed, r.riso0, 0.25, 'near the SBOA418 start value');
});
test('op-amp: DC budget terms (MT-037 / MT-038 / MT-068): Vos·NG, CMOS Ib doubling per 10 °C, the difference stage mismatch term Vcm·4t·G/(1+G)', () => {
  const r = OA.oaSolve(oaSt({ rsrc: 'typed', r1: 1e3, rf: 9e3, rs: 1e3 }));
  near(r.budget[0][1], 150e-6 * 10, 1e-12, 'Vos × NG'); near(r.ibT, 10e-12 * 2 ** 6, 1e-12, 'Ib at 85 °C');
  const rn = 1e3 * 9e3 / 10e3;
  near(r.budget[2][1], (Math.abs(r.ibT * (1e3 - rn)) + 5e-12 * 2 ** 6 / 2 * (1e3 + rn)) * 10, 1e-12, 'bias current term');
  const d = OA.oaSolve(oaSt({ mode: 'diff', rsrc: 'typed', r1: 10e3, rf: 20e3, rs: 0, vdc: 2, rtol: 0.1 })), mm = d.budget.find(b => b[0].startsWith('Resistor mismatch'));
  near(mm[1], 2 * 4 * 1e-3 * 2 / 3, 1e-6, 'mismatch common mode (CMRR = (1 + G) / 4t)');
});
test('op-amp: E96 pairs for the target gain are the best of the series, and a library part sets the fields (estimated maximum: Vos × 4, Ib × 3, CMRR − 10 dB)', () => {
  const r = OA.oaSolve(oaSt({ mode: 'noninv', gain: 10, series: 'E96' }));
  const all = N.seriesValues('E96', 1e2, 1e6);
  let best = Infinity;
  for (const b of all) if (b >= 10e3 / 3.2 && b <= 10e3 * 3.2) for (const a of all) best = Math.min(best, Math.abs((1 + b / a) / 10 - 1));
  close(Math.abs(r.gerr), best, 1e-12, 'no E96 pair with Rf within 3.2× of 10 kΩ does better');
  const q = OAS.SAMPLE.find(x => x.mpn === 'OPA197'), mx = OAD.partFields(q, 'max'), ty = OAD.partFields(q, 'typ');
  near(mx.v.vos, 4 * ty.v.vos, 1e-12, 'Vos max'); near(mx.v.ib, 3 * ty.v.ib, 1e-12, 'Ib max'); close(mx.v.cmrr, ty.v.cmrr - 10, 1e-9, 'CMRR min');
  assert.equal(mx.v.intype, 'cmos'); close(ty.v.gbw, q.fig.gbw, 0, 'GBW');
  const k = { ...OA.defaults().pick, gbwMin: 0, srMin: 0, swMax: 10, iqMax: 1 }, ranked = OAD.rankLight(oaSt({}), OAD.rankQuick(oaSt({}), OAS.SAMPLE, k), 40, null);
  const firstFail = ranked.findIndex(x => x.fail);
  assert.ok(firstFail < 0 || ranked.slice(firstFail).every(x => x.fail), 'failing parts last');
  const ok = ranked.filter(x => !x.fail);
  for (let i = 1; i < ok.length; i++) assert.ok(ok[i].r.errWorst >= ok[i - 1].r.errWorst - 1e-15, 'ranked by DC error');
});
test('op-amp: placed stages (non-inverting, inverting, difference, Riso with Cf and 10 nF) draw with 0 faults; bspice AC gain, −3 dB, loop-gain phase margin and output noise match the calculator', { ...sim }, () => {
  for (const [name, over] of [['noninv', {}], ['inv', { mode: 'inv', gain: 4 }], ['diff', { mode: 'diff', gain: 2, vdc: 1 }], ['riso', { riso: 20, cf: 10e-12, cl: 10e-9 }]]) {
    const r = OA.oaSolve(oaSt(over)), doc = build(OAP.placeOps(r, [10, 10]), 'oa ' + name);
    noFaults(doc, 'oa-' + name);
    const file = save(doc, 'oa-' + name), open = OAP.placeOpen(r), a = open.analysis.args;
    const o = json(run(['ac', file, '--source', a.source, '--fstart', String(a.fStart), '--fstop', String(a.fStop), '--ppd', '80', '--out', 'json']));
    const m = o.series.find(x => x.name === 'V(OUT)').mag_db, ref = m[0], k = m.findIndex(x => x <= ref - 3.0103);
    const f3 = o.f[k - 1] * Math.pow(o.f[k] / o.f[k - 1], (m[k - 1] - (ref - 3.0103)) / (m[k - 1] - m[k]));
    close(ref, open.measurements[0].min + 0.1, 0.02, name + ' passband gain'); near(f3, r.f3, 0.01, name + ' −3 dB');
    const lg = json(run(['loopgain', file, '--at', 'U_OA.out', '--fstart', '10', '--fstop', String(r.o.gbw * 30), '--ppd', '40', '--out', 'json']));
    close(lg.crossings.find(c => c.kind === 'gain').margin, r.lp.pm, 0.5, name + ' phase margin');
    const ns = json(run(['noise', file, '--output', 'OUT', '--source', a.source, '--fstart', String(r.o.fL), '--fstop', String(r.fH), '--ppd', '20', '--out', 'json']));
    near(ns.onoise_total, r.vn, 0.03, name + ' output noise');
    if (process.env.SHOW) console.log(name, ref, f3, r.f3, lg.crossings[0].margin, r.lp.pm, ns.onoise_total, r.vn);
  }
});
test('op-amp: the stage placed with a library part carries its catalog model id and draws with 0 faults (the run needs the model library installed)', { ...sim }, () => {
  const q = OAS.SAMPLE.find(x => x.mpn === 'OPA197'), r = OA.oaSolve(oaSt({ ...OAD.partFields(q, 'typ').v })), ops = OAP.placeOps(r, [10, 10], q.id);
  assert.equal(ops.find(o => o.op === 'add' && o.part.id === 'U_OA').part.p.modelId, q.id);
  noFaults(build(ops, 'oa model'), 'oa-model');
});

/* ================================================================ Simple and Advanced */
test('links: a value typed in Simple goes to the Advanced path, an untouched Simple default leaves the Advanced default alone', async () => {
  const defs = Object.fromEntries(await Promise.all(['opamp', 'filter', 'divider', 'atten'].map(async id => [id, (await vite.ssrLoadModule(`/src/calc/defs/${id}.ts`)).default ?? (await vite.ssrLoadModule('/src/calc/types.ts')).CALCS.find(d => d.id === id)])));
  const st = (d, c = {}) => ({ v: Object.fromEntries(d.fields.map(f => [f.key, f.value])), c: { ...Object.fromEntries((d.choices ?? []).map(x => [x.key, x.value])), ...c }, solve: d.solveDefault });
  const link = (id, simple, adv) => defs[id].advanced.links.find(l => l.simple === simple && l.adv === adv);
  const to = (id, simple, adv, x, c) => { const l = link(id, simple, adv), s = st(defs[id], c); return l.toAdv ? l.toAdv(x, s, {}) : x; };
  // op-amp: gain 20 typed carries, the default 10 does not; A0 in V/V is Aol in dB; ±15 V rails
  assert.equal(to('opamp', 'gain', 'gain', 20), 20); assert.ok(Number.isNaN(to('opamp', 'gain', 'gain', 10)));
  close(to('opamp', 'a0', 'a0db', 1e6), 120, 1e-9, 'A0 in dB'); close(link('opamp', 'a0', 'a0db').toSimple(120), 1e6, 1e-6, 'Aol back to V/V');
  assert.equal(to('opamp', 'vs', 'vn', 12), -12);
  // filter: the RC cutoff carries when typed, the ladder cutoff only for a ladder
  assert.equal(to('filter', 'f', 'fc', 2e3), 2e3); assert.ok(Number.isNaN(to('filter', 'f', 'fc', 2e3, { cfg: 'PI' })));
  assert.equal(to('filter', 'fl', 'fc', 5e6, { cfg: 'PI' }), 5e6);
  // divider: the Solve supply sets the nominal input and ±10 % around it; the Pick input only in Pick mode
  assert.equal(to('divider', 'vs', 'vinNom', 24), 24); close(to('divider', 'vs', 'vinMax', 24), 26.4, 1e-12, 'max'); assert.ok(Number.isNaN(to('divider', 'vin', 'vinNom', 24)));
  assert.equal(to('divider', 'vin', 'vinNom', 24, { mode: 'pick' }), 24);
  // pads: Pi / T and the series map across
  assert.deepEqual(defs.atten.advanced.choiceLinks.find(l => l.simple === 'tab').map, { PI: 'pi', T: 't' });
  // the Advanced defaults the four views open with
  for (const id of ['opamp', 'filter', 'divider', 'atten']) assert.ok(defs[id].advanced.defaults().tab === 'design', id);
});

/* ================================================================ the runs beyond AC (0.8.1 analyses): step, worst case, Monte Carlo, sampling, parasitics */
const msOf = open => JSON.stringify(open.measurements.map(m => { const { args, ...rest } = m; return { ...rest, ...(args ?? {}) }; }));
const runIn = (args, input) => { try { return execFileSync(EXE, args, { env, encoding: 'utf8', timeout: 170000, input, stdio: ['pipe', 'pipe', 'pipe'] }); } catch (e) { return (e.stdout || '') + (e.stderr || ''); } };
/** a transient run then the open's measurements, as the app runs them after placing: [{name, value, pass}] */
function tranMeasure(file, open) {
  const a = open.analysis.args, out = runIn(['app', '--file', file, '--scratch', 'batch', '-'], `simulate tran --stop ${a.stop} --max-step ${a.maxStep}\n{"tool":"measure","args":{"measurements":${msOf(open)}}}\n`);
  const line = out.split('\n').find(l => l.startsWith('{"line":2'));
  assert.ok(line, out.slice(0, 600));
  return JSON.parse(line).result.results;
}
/** the tolerance run of an open (worst case or Monte Carlo) on base 'op' or 'ac' (ac: the setup the placement stored) */
function tolRun(file, open, ac) {
  const a = open.analysis.args, args = ['app', '--file', file, '--scratch', 'tolerance', a.base, '--mode', a.mode, '--runs', String(a.runs), '--seed', String(a.seed), '--measurements', msOf(open)];
  if (ac) args.push('--source', ac.source, '--f-start', String(ac.fStart), '--f-stop', String(ac.fStop), '--pts-per-dec', String(ac.ppd));
  const out = runIn(args, '');
  return json(out).measurements[0];
}
const placeTo = (ops, name) => { const doc = build(ops, name); noFaults(doc, name); return save(doc, name); };

test('op-amp: the placed step run (small step, then full swing) gives the calculator\'s overshoot within 3 points and its 10-90 % time within 12 %', { ...sim }, () => {
  for (const [name, over] of [['noninv', {}], ['inv', { mode: 'inv', gain: 4 }], ['diff', { mode: 'diff', gain: 2, vdc: 0 }], ['riso', { riso: 20, cf: 10e-12, cl: 10e-9 }]]) {
    const r = OA.oaSolve(oaSt(over)), open = OAP.stepOpen(r), res = tranMeasure(placeTo(OAP.placeOps(r, [10, 10], null, 'step'), 'oa-step-' + name), open);
    close(res[0].value, r.stS.os * 100, 3, name + ' overshoot %'); near(res[1].value, OA.riseTime(r.stepL), 0.12, name + ' edge time');
    assert.ok(res.every(x => x.pass), name + ' ' + JSON.stringify(res));
  }
});
test('op-amp: the placed worst case (R1, Rf, R3, R4 at their tolerance, Vos as vos_max) spans the calculator\'s corners', { ...sim }, () => {
  for (const [name, over] of [['noninv', {}], ['inv', { mode: 'inv', gain: 4 }], ['diff', { mode: 'diff', gain: 2, vdc: 0 }], ['riso', { riso: 20, cl: 10e-9 }]]) {
    const r = OA.oaSolve(oaSt(over)), w = OA.oaWorstDC(r), m = tolRun(placeTo(OAP.placeOps(r, [10, 10], null, 'worst'), 'oa-worst-' + name), OAP.worstOpen(r));
    near(m.max, w.max, 2e-5, name + ' max'); near(m.min, w.min, 2e-5, name + ' min'); near(m.nominal, w.nom, 2e-5, name + ' nominal');
    assert.equal(m.yieldPct, 100, name + ' every corner inside the placed limits');
  }
});
test('filter: the placed step run gives the overshoot within 1 point and the 1 % settling within 5 % (low pass), the undershoot within 3 % of the gain (high pass)', { ...sim }, () => {
  for (const [name, over] of [['sk-lp4', {}], ['bessel5', { apx: 'bessel', n: 5 }], ['mfb-hp3', { pass: 'high', topo: 'mfb', n: 3, gain: 2, fstop: 300 }]]) {
    const r = FL.flSolve(flSt(over)), res = tranMeasure(placeTo(FLP.placeOps(r, [10, 10], 'step'), 'fl-step-' + name), FLP.stepOpen(r));
    if (r.low) { close(res[0].value, r.os * 100, 1, name + ' overshoot'); near(res[1].value, r.ts, 0.05, name + ' settling'); }
    assert.ok(res.every(x => x.pass), name + ' ' + JSON.stringify(res));
  }
});
test('filter: the placed Monte Carlo (200 AC runs, every R and C at its tolerance) spreads the −3 dB point as the calculator does', { ...sim }, () => {
  for (const [name, over] of [['sk-lp4', {}], ['bessel5', { apx: 'bessel', n: 5 }]]) {
    const r = FL.flSolve(flSt(over)), open = FLP.tolOpen(r), ops = FLP.placeOps(r, [10, 10], 'tol');
    const ac = ops.find(o => o.op === 'set' && o.id === '$doc').value;
    const m = tolRun(placeTo(ops.filter(o => !(o.op === 'set' && o.id === '$doc')), 'fl-tol-' + name), open, ac);
    const sd = Math.sqrt(r.f3s.reduce((s, x) => s + x * x, 0) / r.f3s.length) * r.f3c;
    near(m.mean, r.f3c, 0.01, name + ' mean −3 dB'); near(m.sigma, sd, 0.25, name + ' sigma of the −3 dB point'); assert.ok(m.yieldPct >= 99, name + ' inside the band');
  }
});
test('divider: the placed worst case at T max (tolerance corners, tempco raising the output) gives the calculator\'s corners', { ...sim }, () => {
  for (const [name, over] of [['adc', {}], ['res', { load: 'res', rl: 100e3 }], ['net', { trk: 'network', tol: 0.05 }]]) {
    const r = DV.dvSolve(dvSt(over)), h = DVP.hotCorners(r), m = tolRun(placeTo(DVP.placeOps(r, [10, 10], 'worst'), 'dv-worst-' + name), DVP.worstOpen(r));
    near(m.max, h.max, 1e-9, name + ' max'); near(m.min, h.min, 1e-9, name + ' min');
    close(h.max, r.o.vinNom * r.corner(r.o.tmax)[1] - (r.o.load === 'adc' ? 0 : 0), r.o.load === 'adc' ? 2e-3 : 1e-12, name + ' the calculator\'s worst high at T max');
  }
});
test('divider: the placed sampling run (switch, Cs emptied between samples) holds the calculator\'s sampled value on Cs', { ...sim }, () => {
  for (const [name, over] of [['cf', {}], ['no-cf', { cf: 0, tacq: 0.3e-6 }], ['cf-fast', { fsamp: 50e3, cf: 10e-9 }]]) {
    const r = DV.dvSolve(dvSt(over)), res = tranMeasure(placeTo(DVP.placeOps(r, [10, 10], 'sample'), 'dv-sample-' + name), DVP.sampleOpen(r));
    const se = r.vNom - r.leak - DVP.sampledValue(r);
    close(res[0].value, DVP.sampledValue(r), Math.max(0.1 * se, r.lsb / 20), name + ` sampled (error ${(se / r.lsb).toFixed(2)} LSB)`);
    assert.ok(res[0].pass, name);
  }
});
test('pads: the placed pad with ESL and Cp on each resistor gives the calculator\'s response at fmax within 0.05 dB, and the worst case of the tolerance its corners', { ...sim }, () => {
  for (const [name, over] of [['pi-e24', {}], ['bt', { topo: 'bt', db: 6, series: 'E96' }], ['l-75-50', { topo: 'L', z1: 75, z2: 50, series: 'E96', fmax: 3e9 }]]) {
    const r = AT.atSolve(atSt(over)), g = ATP.parGains(r, r.o.fmax);
    const a = acAt(placeTo(ATP.placeOps(r, [10, 10], 'par'), 'pad-par-' + name), 'V_PAD', r.o.fmax, ['V(OUT)', 'V(IN)'], 1.2);
    close(a['V(OUT)'], g.out, 0.05, name + ' V(OUT) at fmax'); close(a['V(IN)'], g.inp, 0.05, name + ' V(IN) at fmax');
    const ops = ATP.placeOps(r, [10, 10], 'worst'), w = ATP.worstGains(r);
    const m = tolRun(placeTo(ops.filter(o => !(o.op === 'set' && o.id === '$doc')), 'pad-worst-' + name), ATP.worstOpen(r), ATP.WORST_AC);
    close(m.max, w.max, 0.002, name + ' worst max'); close(m.min, w.min, 0.002, name + ' worst min'); assert.equal(m.yieldPct, 100, name);
  }
});

test('picker: a figure the catalog does not carry shows "not in catalog" and never ranks a part better (90th percentile fill, ranked after complete parts)', () => {
  const base = OAS.SAMPLE.find(x => x.mpn === 'OPA197');
  // a twin with the bench's Ib, CMRR and drift missing, and one with an excellent (but missing) offset story
  const twin = { ...base, id: 'twin', mpn: 'TWIN', bench: { ...base.bench, ib: null, ios: null, cmrr: null, drift: null } };
  const rows = [...OAS.SAMPLE, twin];
  const pf = OAD.partFields(twin, 'max');
  assert.deepEqual(pf.missing.sort(), ['cmrr', 'ib', 'inn', 'ios', 'tcvos']);   // in: CMOS or bipolar is not known without Ib for (const k of pf.missing) assert.equal(pf.tags[k], 'n', k + ' tagged not in catalog');
  const pess = OAD.pessimistic(rows, 'max'), typed = OA.defaults();
  assert.ok(pess.ib >= 0 && pess.cmrr > 0, 'percentiles');
  const k = { ...typed.pick, gbwMin: 0, srMin: 0, swMax: 10, iqMax: 1 }, ranked = OAD.rankQuick(oaSt({}), rows, k);
  const iT = ranked.findIndex(x => x.q.id === 'twin'), iB = ranked.findIndex(x => x.q.id === base.id), t = ranked[iT], b = ranked[iB];
  assert.deepEqual(t.gaps.sort(), ['cmrr', 'ib', 'inn', 'ios', 'tcvos']);
  assert.ok(t.r.errWorst >= b.r.errWorst - 1e-15, `the twin's DC error ${t.r.errWorst} is not better than the complete part's ${b.r.errWorst}`);
  if (t.fail === b.fail) assert.ok(iT > iB, 'the incomplete twin ranks after the complete part');
  // each filled figure is at least as bad as the typed value and as the library's 90th percentile
  const o2 = oaSt({}); assert.ok(t.r.o.ib >= Math.max(o2.ib, pess.ib) * (1 - 1e-12) && t.r.o.cmrr <= Math.min(o2.cmrr, pess.cmrr) + 1e-12, 'pessimistic fill');
});

/* ---------- the vendor models (the model library installed with the app; ngspice runs from a folder outside the repo) */
// BSPICE_MODEL_EXE names a bspice with the library beside it; BSPICE_MODELS is the library FOLDER (the tier runner sets it), never
// an exe: taken as one, every run here failed and read empty output
const MODEL_EXE = [process.env.BSPICE_MODEL_EXE, 'D:/BetterSPICE-temp/agents/lead/bspice081/bspice.exe', EXE].find(p => p && fs.existsSync(p) && fs.statSync(p).isFile());
const runOut = args => { try { return execFileSync(MODEL_EXE, args, { env, cwd: path.dirname(work), encoding: 'utf8', timeout: 120000, stdio: ['ignore', 'pipe', 'pipe'] }); } catch (e) { return (e.stdout || '') + (e.stderr || ''); } };
// ready: an exe, ngspice it can reach, and the library (beside the exe, or BSPICE_MODELS)
const modelsReady = (() => { if (!MODEL_EXE) return false; const d = path.dirname(MODEL_EXE); return (fs.existsSync(path.join(d, 'vendor')) || !!env.BSPICE_NGSPICE) && (fs.existsSync(path.join(d, 'models')) || !!env.BSPICE_MODELS); })();
test('op-amp: placed with the vendor model of OPA197, OPA2156 and the bipolar OPAx211 (pins mapped by name), the AC gain matches the calculator within 0.05 dB and the DC output stays inside its offset budget', { skip: EXE && modelsReady ? false : 'no bspice with the model library' }, async () => {
  const PR = await vite.ssrLoadModule('/src/panels/library/pinroles.ts');
  const rows = JSON.parse(fs.readFileSync(path.join(here, '..', 'public', 'catalog', 'picker', 'opamps.json'), 'utf8')).rows, list = JSON.parse(fs.readFileSync(path.join(here, '..', 'public', 'catalog', 'models-opamp.json'), 'utf8'));
  for (const mpn of ['OPA197', 'OPA2156', 'OPAx211']) {
    const q = rows.find(x => x.mpn === mpn), m = list.find(x => x.id === q.id), pinmap = PR.rolePinmap('opamp', '5pin', m.pins);
    assert.deepEqual(pinmap, [0, 1, 4, 2, 3], mpn + ' IN+ IN- VCC VEE OUT');
    const f = OAD.partFields(q, 'typ'), r = OA.oaSolve(oaSt({ ...f.v, mode: 'noninv', cl: 0 }));
    const doc = build(OAP.placeOps(r, [10, 10], { id: q.id, pinmap }), 'oa vendor ' + mpn); noFaults(doc, 'oa-vendor-' + mpn);
    const file = save(doc, 'oa-vendor-' + mpn), a = OAP.modelOpen(r, mpn).analysis.args;
    const o = json(runOut(['ac', file, '--source', a.source, '--fstart', String(a.fStart), '--fstop', String(a.fStop), '--ppd', '20', '--out', 'json']));
    const mag = o.series.find(x => x.name === 'V(OUT)').mag_db, k = mag.findIndex(x => x <= mag[0] - 3.0103);
    close(mag[0], 20 * Math.log10(r.h0), 0.05, mpn + ' gain');
    // the model's own offset (the catalog bench Vos) times the noise gain, give or take the bias-current term of the budget
    const op = json(runOut(['op', file])), vo = op.node_v[op.net_names.indexOf('OUT')], dc = q.fig.vos * r.ng, off = r.budget[2][1] * 1.05 + 1e-6;
    assert.ok(Math.abs(vo - dc) <= off, `${mpn} DC output ${vo} against Vos·NG ${dc}, bias term ±${off}`);
    if (process.env.SHOW) console.log(mpn, 'gain', mag[0], 'f3', o.f[k], 'calc', r.f3, 'Vout', vo, 'budget', off);
  }
});
