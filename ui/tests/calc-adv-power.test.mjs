// The buck / boost Advanced view (ui/src/calc/adv/buck) against outside references, and the circuit its Verify tab
// places, simulated headless with bspice: the simulated inductor ripple, peak, output mean and ripple within the limits
// the Verify tab puts on its measurements.
// References: TI SLVA477B (buck power stage) and SLVA372C (boost power stage) equations, TI SLVA061 (boost RHP zero),
// TI SLYT670 (buck input capacitor RMS), TI SNVA555 / Ridley 1991 (slope compensation Se ≥ Sf / 2), TI LM5164 datasheet
// (Vin,max = Vout / (ton,min · fs)), Coilcraft Doc 361 (Irms is a 40 °C rise; DCR temperature coefficient of copper),
// the Vishay IHLP model law flux = L0·2a·tanh(i / 2a), and the mockup's own figures (the design mockup,
// the screenshot the owner approved) for the port.
// Run: node --test ui/tests/calc-adv-power.test.mjs   (bspice: BSPICE=<path>, else D:/BetterSPICETest/bspice.exe, else
// the tree's target/release)
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import fs from 'node:fs';
import os from 'node:os';
import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const types = await vite.ssrLoadModule('/src/calc/types.ts');
await vite.ssrLoadModule('/src/calc/defs/index.ts');
const docops = await vite.ssrLoadModule('/src/editor/docops.ts');
const M = await vite.ssrLoadModule('/src/calc/adv/buck/model.ts');
const buck = await vite.ssrLoadModule('/src/calc/defs/buck.ts');
const lib = await vite.ssrLoadModule('/src/calc/adv/buck/lib.ts');
const data = await vite.ssrLoadModule('/src/calc/adv/buck/data.ts');
const view = await vite.ssrLoadModule('/src/calc/adv/buck/place.ts');
const RP = await vite.ssrLoadModule('/src/calc/adv/buck/regplace.ts');
const def = types.CALCS.find(c => c.id === 'buck');

const exeCandidates = [process.env.BSPICE, 'D:/BetterSPICETest/bspice.exe', path.join(here, '..', '..', 'target', 'release', 'bspice.exe')].filter(Boolean);
const EXE = exeCandidates.find(p => { try { return fs.existsSync(p) && /check-drawing/.test(execFileSync(p, ['app', 'help'], { env: { ...process.env, BSPICE_PORT: '1' }, encoding: 'utf8', timeout: 20000, stdio: ['ignore', 'pipe', 'pipe'] })); } catch { return false; } });
const work = fs.mkdtempSync(path.join(process.env.CALC_TEST_TMP || (fs.existsSync('D:/BetterSPICE-temp') ? 'D:/BetterSPICE-temp' : os.tmpdir()), 'calc-power-'));
after(() => fs.rmSync(work, { recursive: true, force: true }));
const run = args => { try { return execFileSync(EXE, args, { env: { ...process.env, BSPICE_PORT: '1' }, encoding: 'utf8', timeout: 60000, stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1 << 28 }); } catch (e) { return (e.stdout || '') + (e.stderr || ''); } };
const json = txt => JSON.parse(txt.slice(txt.indexOf('{\n')));
const sim = { skip: EXE ? false : 'no bspice (set BSPICE)' };
const near = (a, b, rel, msg) => assert.ok(Math.abs(a / b - 1) <= rel, `${msg ?? ''} ${a} vs ${b} (${(Math.abs(a / b - 1) * 100).toFixed(2)} % off, allowed ${rel * 100} %)`);
const out = (r, label) => r.outputs.find(o => o.label === label);

/* ---------- a design as the view builds it ---------- */
const SW = { rhs: 0.018, rls: 0.008, qg: 8e-9, qgd: 2e-9, coss: 300e-12, vdrv: 5, rg: 2.5, vpl: 2.6, tdead: 20e-9, vfb: 0.7, qrr: 10e-9, vf: 0.45, rthHS: 60, rthLS: 60, vramp: 1 };
const design = (stage, over = {}) => { const d = { stage, rect: 'sync', ctl: 'pcm', sw: { ...SW }, ...JSON.parse(JSON.stringify(buck.STAGE_DEFAULTS[stage])) }; for (const [k, v] of Object.entries(over)) d[k] = typeof v === 'object' && !Array.isArray(v) && d[k] && typeof d[k] === 'object' ? { ...d[k], ...v } : v; return d; };
// the mockup's buck design (the screenshot the owner approved)
const MOCK = design('buck', { p: { vinMin: 9, vinNom: 12, vinMax: 16, vout: 3.3, ioutMax: 4, ioutMin: 0.2, fs: 500e3, ripple: 30, ta: 40, ilim: 6.5, tdly: 80e-9, tonMin: 80e-9, toffMin: 150e-9, tss: 1e-3, se: 0.5e6 },
  ind: { src: 'part', l: 4.7e-6, tol: 20, isat: 7.6, satDef: 30, satT: 25, irms: 6.2, dcr: 0.018, mat: 'comp', coreK: 1, curve: null }, cout: { c: 22e-6, n: 3, vr: 10, pkg: '1206', esr: 0.003, esl: 0.4e-9, dvMax: 0.033, step: 2, fcFrac: 10 } });

/* ---------- 1. the stage equations ---------- */
test('TI SLVA477: buck L for the ripple target at Vin max, L = Vout (Vin - Vout) / (dIL fs Vin)', () => {
  near(M.lFor(false, 12, 5, 2, 500e3, 30), 5 * 7 / (0.6 * 500e3 * 12), 1e-12);
  near(M.lFor(false, 12, 5, 2, 500e3, 30), 9.722e-6, 1e-3);
  // the worst corner is Vin max: 9 to 16 V, 5 V, 2 A
  near(M.lReqOf(false, [9, 12, 16], 5, 2, 500e3, 30), 5 * 11 / (0.6 * 500e3 * 16), 1e-12);
});
test('TI SLVA372: boost L = Vin D / (fs dIL), the worst Vin is 2/3 Vout inside the range', () => {
  // 5 V to 12 V, 1 A, 30 % of Iin = Iout / (1 - D)
  const D = 1 - 5 / 12, Iin = 1 / (1 - D);
  near(M.lFor(true, 5, 12, 1, 500e3, 30), 5 * D / (500e3 * 0.3 * Iin), 1e-12);
  // L ∝ Vin² (Vout - Vin): 5 to 10 V in, 12 V out has its maximum at 8 V, between the corners
  const at = v => M.lFor(true, v, 12, 1, 500e3, 30);
  near(M.lReqOf(true, [5, 6, 10], 12, 1, 500e3, 30), at(8), 1e-12);
  assert.ok(at(8) > Math.max(at(5), at(6), at(10)));
  // outside the range: the nearer end
  near(M.lReqOf(true, [3.3, 4.2, 5.5], 12, 1, 500e3, 30), at(5.5), 1e-12);
});
test('port of the approved mockup: the buck design gives the screenshot figures', () => {
  const r = M.solve(MOCK);
  near(r.lReq, 4.37e-6, 2e-3, 'L needed');
  near(r.wPk.Ipk, 4.79, 2e-3, 'peak');
  near(r.IpkLim, 6.77, 2e-3, 'peak at limit');
  near(r.IpkSS, 4.81, 2e-3, 'start-up peak');
  near(r.C[1].eta, 0.939, 1e-3, 'efficiency');
  near(r.C[1].ptot, 0.855, 2e-3, 'loss');
  near(r.ripW.tot, 9.35e-3, 2e-3, 'output ripple');
  near(r.Ceff, 55.3e-6, 2e-3, 'C effective');
  near(r.dVin, 0.160, 5e-3, 'input ripple');
  near(r.dvLoop, 0.115, 3e-3, 'load step');
  near(r.dvUnload, 51.5e-3, 2e-3, 'load release');
  near(r.ILrmsW, 4.02, 3e-3, 'RMS');
  const c = M.indCheck(MOCK, r);
  assert.equal(c.st, 'warn');           // the mockup's card says Marginal (ripple 40 % at L -20 %)
  assert.equal(c.rows[0].margin, '1.32× target');
  const bd = M.bode(MOCK, r);
  near(bd.fc, 50e3, 1e-9); near(r.f0, 9.87e3, 1e-3);
});
test('peak at the current limit: the limit plus Vin max / L min over the comparator delay', () => {
  const r = M.solve(MOCK);
  near(r.IpkLim, 6.5 + (16 - 3.3) / (4.7e-6 * 0.8) * 80e-9, 1e-12);
});
test('TI SLYT670: buck input capacitor RMS = Iout sqrt(D (1 - D)) with no ripple, Iout / 2 at D = 0.5', () => {
  const d = design('buck', { p: { vinMin: 10, vinNom: 10, vinMax: 10, vout: 5, ioutMax: 2 }, ind: { l: 1, isat: 1e6, irms: 100 } });
  const pt = M.point(d, 10, 2, 1);
  near(pt.IcinRms, 2 * Math.sqrt(pt.D * (1 - pt.D)), 1e-6);
  assert.ok(Math.abs(pt.IcinRms - 1) < 0.01);   // D ≈ 0.5: Iout / 2
});
test('boost: output capacitor RMS = Iout sqrt(D / (1 - D)), RHP zero = R (1 - D)² / (2 pi L) (TI SLVA061)', () => {
  const d = design('boost'), r = M.solve(d), w = r.wPk;
  near(w.IcoutRms, d.p.ioutMax * Math.sqrt(w.D / (1 - w.D)), 1e-12);
  near(r.frhp, (d.p.vout / d.p.ioutMax) * (1 - w.D) ** 2 / (2 * Math.PI * d.ind.l), 1e-12);
});
test('slope compensation: L min = Vout / (2 Se) for a buck (Se ≥ Sf / 2, TI SNVA555)', () => {
  const r = M.solve(MOCK);
  near(r.lSlope, 3.3 / (2 * 0.5e6), 1e-12);
  // a slope short of Sf / 2 above 50 % duty warns; enough slope does not
  const d = design('buck', { p: { vinMin: 6, se: 0.05e6 } });
  assert.ok(M.warnings(d, M.solve(d)).some(w => /Slope compensation/.test(w)));
  const d2 = design('buck', { p: { vinMin: 6, se: 5e6 } });
  assert.ok(!M.warnings(d2, M.solve(d2)).some(w => /Slope compensation/.test(w)));
});
test('minimum on-time (TI LM5164: Vin,max = Vout / (ton,min fs)): the warning and the frequency it names', () => {
  const d = design('buck', { p: { vinMax: 16, vout: 1, fs: 2e6, tonMin: 80e-9 } }), r = M.solve(d);
  assert.ok(r.tonMin < 80e-9);
  const w = M.warnings(d, r).find(x => /On-time .* at Vin max/.test(x));
  assert.ok(w);
  // the frequency named: D(Vin max) / ton,min with 10 % margin, which is Vout / (Vin,max ton,min) for the ideal duty
  const f = r.C[2].D / 80e-9 * 0.9;
  assert.ok(w.includes(M.eng(f, 'Hz')), w);
  near(f, 0.9 * r.C[2].D / 80e-9, 1e-12);
});
test('Coilcraft Doc 361: Irms is a 40 °C rise, the rise scales with the inductor loss over the loss at the rating', () => {
  const r = M.solve(MOCK);
  near(r.dTind, 40 * r.Pind / (6.2 ** 2 * 0.018 * 1.14), 1e-12);
});
test('Vishay IHLP law: L / L0 = sech²(i / 2a) drops 21.4 % at i = a, 20 % at 0.962 a', () => {
  const c = { k: 'tanh', a: 10 };
  near(1 - M.curveRatio(c, 10), 0.2135, 1e-3);
  near(M.iAtDrop(c, 0.2), 9.624, 1e-3);
  // a power law through the Würth 10 % and 30 % points goes through both
  const s = data.SAMPLE_INDS.find(q => q.mpn === '74439334047');
  near(M.curveRatio(s.curve, 3.3), 0.9, 1e-9); near(M.curveRatio(s.curve, 7.5), 0.7, 1e-9);
});
test('the engine isat (50 % point) from a datasheet Isat: × 1.53 at a 30 % drop, × 2 at 20 %, × 3 at 10 %', () => {
  for (const [drop, k] of [[30, 1.5275], [20, 2], [10, 3]]) {
    const d = design('buck', { ind: { isat: 4.5, satDef: drop } }), pl = M.placed(d, M.solve(d), 2);
    near(pl.ind.isat, 4.5 * k, 2e-4, `${drop} %`);
    // the engine law 1 / (1 + (i / isat)²) keeps the datasheet point
    near(1 / (1 + (4.5 / pl.ind.isat) ** 2), 1 - drop / 100, 2e-4);
  }
});
test('E6 inductor values: the next value at or above the need (3 % slack)', () => {
  assert.equal(M.indStd(9.722e-6), 10e-6); assert.equal(M.indStd(4.4e-6), 4.7e-6); assert.equal(M.indStd(5.2e-6), 6.8e-6); assert.equal(M.indStd(4.8e-6), 4.7e-6); assert.equal(M.indStd(11.5e-6), 15e-6);
  assert.equal(buck.indStd(9.722e-6), 10e-6); assert.equal(buck.indStd(5.2e-6), 6.8e-6);
});

/* ---------- 2. Simple view fixes ---------- */
const sState = (over = {}, ch = {}, solve) => { const v = {}; for (const f of def.fields) v[f.key] = f.value; Object.assign(v, over); const c = {}; for (const x of def.choices) c[x.key] = x.value; Object.assign(c, ch); return { v, c, solve }; };
test('Simple: a synchronous stage below the boundary stays in CCM with I(L) < 0, a diode stage goes DCM', () => {
  const sync = def.solve(sState({ l: 1e-7, iout: 0.1 }, {}, undefined));
  assert.equal(out(sync, 'Mode at this load').text, 'CCM, I(L) < 0');
  assert.ok(sync.warnings.some(w => /goes negative/.test(w)) && !sync.warnings.some(w => /runs discontinuous/.test(w)));
  const dio = def.solve(sState({ l: 1e-7, iout: 0.1 }, { rect: 'diode' }, undefined));
  assert.equal(out(dio, 'Mode at this load').text, 'DCM');
  assert.ok(dio.warnings.some(w => /runs discontinuous/.test(w)));
  // the E6 value
  assert.equal(out(def.solve(sState({}, {}, 'l')), 'Inductance, E6').value, 10e-6);
});
test('Simple and Advanced share the values: links both ways, stage and rectifier', () => {
  const st = sState({ vin: 20, vout: 3.3, iout: 3, esr: 0.01 }, { tab: 'buck', rect: 'diode' }, 'l');
  let a = def.advanced.defaults();
  for (const l of def.advanced.links) { const y = l.toAdv ? l.toAdv(st.v[l.simple], st, a) : st.v[l.simple]; if (Number.isFinite(y)) a = setPath(a, l.adv, y); }
  assert.equal(a.p.vinNom, 20); assert.equal(a.p.vout, 3.3); assert.equal(a.p.ioutMax, 3);
  near(a.cout.esr, 0.01 * a.cout.n, 1e-12);       // the Simple ESR is the bank's: ESR each = ESR × count
  assert.equal(a.ind.l, 15e-6);                    // Simple solves L: not pushed
  const d = view.designOf(a), r = M.solve(d);
  assert.deepEqual(r.vins, [9, 20, 20]);           // a nominal above the max widens the range
  const back = def.advanced.links.find(l => l.simple === 'esr');
  near(back.toSimple(a.cout.esr, a, st), 0.01, 1e-12);
});
function setPath(o, p, v) { const ks = p.split('.'); const out = { ...o }; let c = out; for (let i = 0; i < ks.length - 1; i++) { c[ks[i]] = { ...c[ks[i]] }; c = c[ks[i]]; } c[ks[ks.length - 1]] = v; return out; }

/* ---------- 3. library rows ---------- */
test('picker rows: inductors.json rows (Vishay tanh, Murata header Imax, Würth without ratings) and the sample', () => {
  const v = lib.indRow({ id: 'x', mpn: 'IHLP-4040DZ-01 4.7', vendor: 'Vishay', fam: 'IHLP', model: 'm', lib: 'l', L: 4.7e-6, tol: 20, Lm: 4.7e-6, dcr: { typ: 0.015, max: null, src: 'm' }, rp: 6100, cp: 15e-12, isat: [{ drop: 10, a: 12, src: 'm' }, { drop: 30, a: 23, src: 'm' }], irms: { a: 9.5, dt: 40, src: 'm' }, size: [10.16, 10.16, null], sizeSrc: 'code', core: 'powder', curve: { kind: 'tanh', a: 17, ipk: 9.5 }, sim: 'converted', live: 'approx' });
  assert.equal(v.curve.k, 'tanh'); assert.equal(v.mat, 'powder'); assert.ok(Number.isNaN(v.sz[2])); assert.equal(v.satModel, true); assert.equal(v.isat.drop, 30);
  const m = lib.indRow({ id: 'y', mpn: '1217ASH4R7N', vendor: 'Murata', L: 4.7e-6, tol: 30, dcr: { typ: 0.0142 }, isat: [{ drop: null, a: 6.3, src: 'h' }], irms: { a: 6.3, src: 'h' }, size: [8, 8, 4.5], core: 'composite', curve: null, sim: 'pspice' });
  assert.equal(m.isat.drop, 30); assert.equal(m.isat.src, 'a'); near(M.curveRatio(m.curve, 6.3), 0.7, 1e-9); assert.equal(m.sim, 'pspice');
  const w = lib.indRow({ id: 'z', mpn: '744', vendor: 'Würth Elektronik', L: 10e-6, dcr: { typ: 0.02 }, isat: [], irms: null, size: null, curve: null, sim: 'runs' });
  assert.equal(w.curve, null); assert.equal(w.irms, null);
  // ranked: the Würth row has no data, the Vishay row runs the design
  const d = design('buck', { p: { vout: 3.3, ioutMax: 4 } }), r = M.solve(d);
  const rows = M.rankLib(d, [v, m, w], { ...M.pickWindow(r.lReq), lmin: 1e-6, lmax: 20e-6, isatM: 1, irmsM: 1.2, side: 13.5, hmax: 7, vend: {}, satOnly: false, noIsat: true, hideFail: false, prio: 'bal', sel: null });
  assert.equal(rows.length, 3); assert.ok(rows[2].noData);
  // the sample: every row has a size and the 30 % current of its curve
  for (const q of data.SAMPLE_INDS) if (q.curve) assert.ok(M.iAtDrop(q.curve, 0.3) > 0, q.mpn);
  const rg = lib.regRow({ id: 'r', mpn: 'TPS54620', kind: 'conv', topo: 'buck', sync: true, vin: [4.5, 17], vout: [0.8, 15], iout: 6, fs: [200e3, 1.6e6], fsFixed: false, ctl: 'pcm', rds: [0.026, 0.019], comp: 'ext', vref: 0.8, sim: 'converted' });
  assert.equal(rg.st, 'converted'); assert.deepEqual(rg.fs, [200e3, 1.6e6]);
  const rows2 = M.rankRegs(design('buck'), [rg, ...data.SAMPLE_REGS], { vinM: 1.1, rect: 'any', kind: 'any', simOnly: false, hideFail: false, sel: null });
  assert.ok(rows2.length > 5 && rows2.every(x => x.q.topo === 'buck'));
});

/* ---------- 4. the placed circuit, simulated ---------- */
const tran = (p, stop, step) => json(run(['tran', p, '--stop', String(stop), '--max-step', String(step), '--probes', 'V(OUT),I(L_PS)', '--out', 'json']));
const ser = (o, n) => o.series.find(s => s.name === n).values;
const pp = a => Math.max(...a) - Math.min(...a);
const mean = a => a.reduce((x, y) => x + y, 0) / a.length;
function drawing(doc, name) {
  const p = path.join(work, name + '.check.bsc'); fs.writeFileSync(p, JSON.stringify(doc));
  return JSON.parse(run(['app', '--file', p, 'check-drawing']));
}
function placeAndRun(name, d, corner) {
  const r = M.solve(d), s = view.placeSpec(d, r, corner);
  let doc = docops.emptyDoc(name);
  for (const o of buck.placeStage(s.spec, { selection: [], placeAt: [10, 10] })) doc = docops.applyOp(doc, o).doc;
  const c = drawing(doc, name);
  assert.equal(c.faults, 0, JSON.stringify(c.lines));
  const p = path.join(work, name + '.bsc'); fs.writeFileSync(p, JSON.stringify(doc));
  const a = s.open.analysis.args, o = tran(p, a.stop, a.maxStep);
  const idx = []; for (let i = 0; i < o.t.length; i++) if (o.t[i] >= s.from) idx.push(i);
  const il = idx.map(i => ser(o, 'I(L_PS)')[i]), vo = idx.map(i => ser(o, 'V(OUT)')[i]);
  const got = { 'Output mean': mean(vo), 'Inductor ripple current': pp(il), 'Inductor peak': Math.max(...il), 'Output ripple': pp(vo) };
  for (const m of s.open.measurements) assert.ok(got[m.name] >= m.min && got[m.name] <= m.max, `${name} ${m.name} ${got[m.name]} not in [${m.min}, ${m.max}]`);
  return { s, got, il, vo, t: idx.map(i => o.t[i]) };
}
test('Verify: the buck stage placed at Vin max (Ron, DCR, isat, ESR, DC bias) simulates within the measurement limits', { ...sim }, () => {
  const { s, got } = placeAndRun('buck-sync', design('buck'), 2);
  near(got['Inductor ripple current'], s.pl.pred.dil, 0.05, 'ripple');
  near(got['Inductor peak'], s.pl.pred.ipk, 0.02, 'peak');
  near(got['Output mean'], 5, 0.01, 'mean');
});
test('Verify: buck with a diode, at Vin min', { ...sim }, () => {
  placeAndRun('buck-diode', design('buck', { rect: 'diode' }), 0);
});
test('Verify: boost stage at Vin min', { ...sim }, () => {
  const { s, got } = placeAndRun('boost-sync', design('boost'), 0);
  near(got['Inductor peak'], s.pl.pred.ipk, 0.02, 'peak');
});
test('Verify: a Vishay part near saturation (lisat from its tanh law): the simulated ripple follows the curve', { ...sim }, () => {
  // IHLP-2525CZ-01 4.7 µH (a = 10 A) at 7 A: L has dropped about 10 %, the ripple rises with it
  const q = data.SAMPLE_INDS.find(x => x.mpn === 'IHLP-2525CZ-01 4.7 µH');
  const d = design('buck', { p: { vinMin: 9, vinNom: 12, vinMax: 16, vout: 3.3, ioutMax: 7, ilim: 9 }, ind: M.indFromLib(q), cout: { c: 22e-6, n: 3, esr: 0.003 } });
  const { s, got } = placeAndRun('buck-vishay', d, 2);
  assert.ok(s.pl.pred.lAvg < 0.92 * q.L, 'the part is in its roll-off');
  near(got['Inductor ripple current'], s.pl.pred.dil, 0.05, 'ripple');
  // with a flat L the ripple would be lower than measured
  const flat = (16 - 3.3 - 7 * (0.018 + d.ind.dcr)) * s.pl.d / (500e3 * q.L);
  assert.ok(got['Inductor ripple current'] > flat * 1.05, `${got['Inductor ripple current']} vs flat ${flat}`);
});
test('Simple (fix): the placed synchronous stage below the boundary keeps CCM with a negative valley (no DCM)', { ...sim }, () => {
  const st = sState({ iout: 0.1, l: 2.2e-6 }, {}, undefined), r = def.solve(st);
  const a = def.actions.find(x => x.id === 'place'), ops = a.ops(st, r, { selection: [], placeAt: [10, 10] }), open = a.open(st, r, { selection: [], placeAt: [10, 10] });
  let doc = docops.emptyDoc('fccm'); for (const o of ops) doc = docops.applyOp(doc, o).doc;
  const p = path.join(work, 'fccm.bsc'); fs.writeFileSync(p, JSON.stringify(doc));
  const o = tran(p, open.analysis.args.stop, open.analysis.args.maxStep), from = open.measurements[0].args.from;
  const il = []; for (let i = 0; i < o.t.length; i++) if (o.t[i] >= from) il.push(ser(o, 'I(L_PS)')[i]);
  assert.ok(Math.min(...il) < -0.5, `valley ${Math.min(...il)}`);
  near(Math.min(...il), r.extra.imin, 0.1, 'valley');
  assert.equal(out(r, 'Mode at this load').text, 'CCM, I(L) < 0');
});

/* ---------- 5. 0.8.1 follow-up: ranking sizes, three corners, top 3 as vendor models, L(I) bench, regulator ---------- */
const place = view;
const MODELS = process.env.BSPICE_MODELS || 'D:/BetterSPICETest/models';
const runM = args => { try { return execFileSync(EXE, args, { env: { ...process.env, BSPICE_PORT: '1', BSPICE_MODELS: MODELS }, encoding: 'utf8', timeout: 120000, stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1 << 28 }); } catch (e) { return (e.stdout || '') + (e.stderr || ''); } };
const simV = { skip: !EXE ? 'no bspice' : !fs.existsSync(path.join(MODELS, 'library', 'raw', 'vishay')) ? 'no vendor model library (BSPICE_MODELS)' : false };
const pickerFile = path.join(here, '..', 'public', 'catalog', 'picker', 'inductors.json');
function runPlacement(name, pl, measure = true) {
  let doc = docops.emptyDoc(name);
  for (const o of pl.ops({ selection: [], placeAt: [10, 10] })) doc = docops.applyOp(doc, o).doc;
  const c = drawing(doc, name);
  assert.equal(c.faults, 0, JSON.stringify(c.lines)); assert.equal(c.todo, 0, JSON.stringify(c.lines));
  if (!measure) return null;
  const p = path.join(work, name + '.bsc'); fs.writeFileSync(p, JSON.stringify(doc));
  const a = pl.open.analysis.args, sigs = [...new Set(pl.open.measurements.map(m => m.signal))].join(',');
  const txt = runM(['tran', p, '--stop', String(a.stop), '--max-step', String(a.maxStep), '--probes', sigs, '--out', 'json', ...(a.method ? ['--method', a.method] : [])]);
  const o = json(txt), got = {};
  for (const m of pl.open.measurements) {
    const v = o.series.find(s => s.name === m.signal).values;
    if (m.kind === 'at') { const k = o.t.findIndex(t => t >= m.args.at); got[m.name] = v[k]; }
    else { const y = []; for (let k = 0; k < o.t.length; k++) if (o.t[k] >= m.args.from) y.push(v[k]); got[m.name] = m.kind === 'mean' ? mean(y) : m.kind === 'max' ? Math.max(...y) : pp(y); }
    if (m.min !== undefined) assert.ok(got[m.name] >= m.min && got[m.name] <= m.max, `${name} ${m.name} ${got[m.name]} not in [${m.min}, ${m.max}]`);
  }
  return got;
}
test('picker: a part with no footprint or a size too small for its energy never ranks first in Balanced or Smallest', () => {
  // a 60 A, 12 µH part read as 2.8 × 1.8 mm: 21.6 mJ in 35 mm³ is beyond any power inductor (the catalog's best: 2.6 µJ/mm³)
  const fake = { ...data.SAMPLE_INDS.find(q => q.mpn === 'IHLP-4040DZ-01 10 µH'), id: 'fake', mpn: 'FAKE', sz: [2.79, 1.78, NaN], curve: { k: 'tanh', a: 60 } };
  assert.equal(M.sizeCheck(fake, 7), 'implausible');
  assert.equal(M.sizeCheck({ ...fake, sz: [NaN, NaN, NaN] }, 7), 'unknown');
  assert.equal(M.sizeCheck(data.SAMPLE_INDS.find(q => q.mpn === 'IHLP-2525CZ-01 4.7 µH'), 7), undefined);
  const d = design('buck'), r = M.solve(d);
  const rows = fs.existsSync(pickerFile) ? JSON.parse(fs.readFileSync(pickerFile, 'utf8')).rows.map(lib.indRow).filter(Boolean) : data.SAMPLE_INDS;
  for (const prio of ['bal', 'small']) {
    const ranked = M.rankLib(d, [fake, ...rows], { ...M.pickWindow(r.lReq), isatM: 1, irmsM: 1.2, side: 13.5, hmax: 7, vend: {}, satOnly: false, noIsat: false, hideFail: false, prio, sel: null });
    const ok = x => !x.fail && !x.noData;
    assert.ok(!ranked[0].sizeBad, `${prio}: ${ranked[0].q.mpn} first`);
    const firstBad = ranked.findIndex(x => ok(x) && x.sizeBad), lastGood = ranked.map(x => ok(x) && !x.sizeBad).lastIndexOf(true);
    if (firstBad >= 0 && lastGood >= 0) assert.ok(firstBad > lastGood, `${prio}: a part with a bad size ranks before a trusted one`);
  }
});
test('Run three corners: the stage at Vin min, nominal and max in one circuit, every measurement inside its limits', { ...sim }, () => {
  const d = design('buck'), r = M.solve(d), s = place.cornersSpec(d, r);
  assert.equal(s.open.measurements.length, 12);
  const got = runPlacement('corners', s);
  // the ripple grows with Vin for a buck
  assert.ok(got['Inductor ripple current, MIN'] < got['Inductor ripple current, NOM'] && got['Inductor ripple current, NOM'] < got['Inductor ripple current, MAX']);
});
test('Compare top 3 in simulation: the vendor models in the stage (Vishay saturates, Würth flat) land inside the limits', { ...simV }, () => {
  const d = design('buck', { p: { vout: 3.3, ioutMax: 4, ilim: 6.5 }, ind: { l: 4.7e-6 } }), r = M.solve(d);
  const ranked = M.rankLib(d, data.SAMPLE_INDS, { ...M.pickWindow(r.lReq), isatM: 1, irmsM: 1.2, side: 13.5, hmax: 7, vend: {}, satOnly: false, noIsat: false, hideFail: false, prio: 'bal', sel: null });
  const s = place.compareSpec(d, r, ranked);
  assert.equal(s.run.length, 3);
  assert.ok(s.run.every(x => x.q.sim !== 'pspice'));
  assert.equal(s.open.analysis.args.method, 'gear');
  runPlacement('top3', s);
});
test('Measure L(I): the bench of a Vishay model reads its tanh law, a Würth model reads flat', { ...simV }, () => {
  const d = design('buck'), r = M.solve(d);
  const v = data.SAMPLE_INDS.find(q => q.mpn === 'IHLP-2525CZ-01 4.7 µH'), b = place.benchSpec(v, r);
  assert.ok(b.open.measurements.length >= 4 && b.open.measurements.every(m => m.min !== undefined));
  const got = runPlacement('bench-vishay', b);
  // the 30 % point reads 0.7 L0
  const m30 = b.open.measurements.find(m => /30 % point/.test(m.name));
  near(got[m30.name], 0.7 * v.Lm * 1e6, 0.01, '30 % point');
  // the Würth vendor network has no saturation: flat at its model L
  const w = data.SAMPLE_INDS.find(q => q.mpn === '74439334047'), bw = place.benchSpec(w, r);
  const gw = runPlacement('bench-wurth', bw);
  for (const m of bw.open.measurements) near(gw[m.name], w.Lm * 1e6, 0.02, m.name);
});
test('Regulator: placed with its vendor model, drawn with 0 faults; parts that cannot be placed say why', () => {
  const rows = (() => { const f = path.join(here, '..', 'public', 'catalog', 'picker', 'regulators.json'); return fs.existsSync(f) ? JSON.parse(fs.readFileSync(f, 'utf8')).rows.map(lib.regRow).filter(Boolean) : data.SAMPLE_REGS; })();
  let placed = 0;
  for (const q of rows.filter((_, i) => i % 9 === 0)) {
    const st = q.topo === 'boost' ? 'boost' : 'buck', d = design(st, { rect: q.sync ? 'sync' : 'diode' }), r = M.solve(d);
    const c = RP.regPlaceable(q, st, q.vref ?? 0.8);
    if (!c.ok) { assert.ok(c.why && c.why.endsWith('.'), q.mpn); continue; }
    const pl = RP.regPlacement(d, r, q, q.vref ?? 0.8);
    if (EXE) runPlacement('reg-' + q.mpn.replace(/[^\w.-]/g, '_'), pl, false);
    placed++;
    assert.ok(/[Nn]o tested bench|PSpice|does not run/.test(pl.open.note), pl.open.note);
  }
  assert.ok(placed > 10, `${placed} placed`);
  // the divider: Vout = Vref (1 + R1 / R2)
  const q = data.SAMPLE_REGS.find(x => x.mpn === 'TPS54620'), d = design('buck'), pl = RP.regPlacement(d, M.solve(d), { ...q, pinList: ['PWRGD', 'PVIN', 'VIN', 'EN', 'RT_CLK', 'SS_TR', 'GND', 'COMP', 'VSENSE', 'PH', 'BOOT'] }, 0.8);
  near(0.8 * (1 + pl.r1 / pl.r2), 5, 1e-3);
  assert.deepEqual(pl.chk.open, ['PWRGD', 'RT_CLK']);
  assert.equal(RP.regPlaceable({ ...q, pinList: ['VIN', 'SW', 'GND', 'FB'], vref: null }, 'buck', null).ok, false);
  assert.equal(RP.pinRole('PH'), 'sw'); assert.equal(RP.pinRole('VSENSE'), 'fb'); assert.equal(RP.pinRole('PGND_1'), 'gnd'); assert.equal(RP.pinRole('ON_OFF_N'), 'open');
});
