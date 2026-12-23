// Parts Advanced views (LED driver, heatsink and junction, dB and RF budget): the model functions against the outside references the
// research report cites, and the placed circuits run headless through bspice and compared with the calculator.
// Run: BSPICE=D:/BetterSPICETest/bspice.exe node --test ui/tests/calc-adv-parts.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import fs from 'node:fs';
import os from 'node:os';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { CALCS } = await vite.ssrLoadModule('/src/calc/types.ts');
await vite.ssrLoadModule('/src/calc/defs/index.ts');
const LM = await vite.ssrLoadModule('/src/calc/adv/led/model.ts');
const LP = await vite.ssrLoadModule('/src/calc/adv/led/place.ts');
const TM = await vite.ssrLoadModule('/src/calc/adv/thermal/model.ts');
const DM = await vite.ssrLoadModule('/src/calc/adv/db/model.ts');
const DP = await vite.ssrLoadModule('/src/calc/adv/db/place.ts');
const TPL = await vite.ssrLoadModule('/src/calc/adv/thermal/place.ts');
const { applyOp, emptyDoc } = await vite.ssrLoadModule('/src/editor/docops.ts');
const byId = id => CALCS.find(c => c.id === id);

const near = (a, b, rel, what) => assert.ok(Math.abs(a / b - 1) <= rel, `${what}: ${a} vs ${b} (${((a / b - 1) * 100).toFixed(4)} %, allowed ${rel * 100} %)`);
const close = (a, b, abs, what) => assert.ok(Math.abs(a - b) <= abs, `${what}: ${a} vs ${b} (diff ${(a - b).toPrecision(4)}, allowed ${abs})`);

/* ---------- the simulator ---------- */
const exeCandidates = [process.env.BSPICE, 'D:/BetterSPICETest/bspice.exe', path.join(here, '..', '..', 'target', 'release', 'bspice.exe')].filter(Boolean);
const env = { ...process.env, BSPICE_PORT: '1' };
const EXE = exeCandidates.find(p => { try { return fs.existsSync(p) && /check-drawing/.test(execFileSync(p, ['app', 'help'], { env, encoding: 'utf8', timeout: 20000, stdio: ['ignore', 'pipe', 'pipe'] })); } catch { return false; } });
const work = fs.mkdtempSync(path.join(process.env.CALC_TEST_TMP || (fs.existsSync('D:/BetterSPICE-temp') ? 'D:/BetterSPICE-temp' : os.tmpdir()), 'calc-adv-parts-'));
after(() => fs.rmSync(work, { recursive: true, force: true }));
const run = args => { try { return execFileSync(EXE, args, { env, encoding: 'utf8', timeout: 30000, stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1 << 28 }); } catch (e) { return (e.stdout || '') + (e.stderr || ''); } };
const json = txt => { const i = txt.indexOf('{'); if (i < 0) throw new Error('no JSON: ' + txt.slice(0, 400)); return JSON.parse(txt.slice(i)); };
const sim = { skip: EXE ? false : 'no bspice with check-drawing (set BSPICE)' };
const save = (doc, name) => { const p = path.join(work, name + '.bsc'); fs.writeFileSync(p, JSON.stringify(doc)); return p; };
const build = (ops, name) => { let doc = emptyDoc(name); for (const o of ops) doc = applyOp(doc, o).doc; return doc; };
function noFaults(doc, name) { const p = save(doc, name + '.check'); const c = JSON.parse(run(['app', '--file', p, 'check-drawing'])); assert.equal(c.faults, 0, name + ' ' + JSON.stringify(c.lines ?? c.findings)); }
const opAll = file => { const j = json(run(['op', file])); return j; };

/* ================================================================ registration */
test('LED, heatsink and dB have an Advanced view and link their shared values', () => {
  for (const id of ['led', 'thermal', 'db']) {
    const d = byId(id); assert.ok(d.advanced, id);
    const a = d.advanced.defaults(); assert.equal(typeof a, 'object');
    if (id === 'led') { const r = LM.ledSolve(a); assert.equal(r.checks.some(c => c.st === 'bad' && /supply/i.test(c.label)), false); assert.equal(r.warns.some(w => w.bad), false, JSON.stringify(r.warns)); }
    for (const l of d.advanced.links ?? []) { assert.ok(d.fields.some(f => f.key === l.simple), `${id} simple ${l.simple}`); assert.ok(l.adv.split('.').reduce((o, k) => o?.[k], a) !== undefined, `${id} adv ${l.adv}`); }
    for (const l of d.advanced.choiceLinks ?? []) { assert.ok((d.choices ?? []).some(c => c.key === l.simple), `${id} choice ${l.simple}`); assert.ok(l.adv.split('.').reduce((o, k) => o?.[k], a) !== undefined, `${id} adv choice ${l.adv}`); }
  }
});

/* ================================================================ LED */
const VT27 = 1.380649e-23 * 300.15 / 1.602176634e-19;
const ledS = over => ({ ...LM.ledExample(), ...over });
// the engine's LED (docs/DEVICES.md): IS from Vf at if_test, N and RS by colour; the closed form of the resistor, by hand
const vfEngine = (I, vf0, i0, n, rs) => { const is = i0 / (Math.exp((vf0 - i0 * rs) / (n * VT27)) - 1); return n * VT27 * Math.log(I / is + 1) + I * rs; };

test('led: without self-heating or tempco the resistor is (Vs - N Vf) / I with the engine Vf, exact', () => {
  const r = LM.ledSolve(ledS({ rth: 0, tc: 0, driver: 'res', sizeFor: 'typ' }));
  const vf = vfEngine(0.018, 3.0, 0.02, 2.6, 2);
  near(r.d.rEx, (12 - 3 * vf) / 0.018, 1e-9, 'exact R');
  // E24 neighbours of the exact value
  assert.equal(r.d.R, 160); near(r.d.rEx, 169, 0.01, 'about 169 ohm'); assert.ok(r.d.lo <= r.d.rEx && r.d.hi >= r.d.rEx);
});
test('led: self-heating and the datasheet tempco: Tj = Ta + Rth P at the fixed point, Vf moved by TC (T - 25)', () => {
  const r = LM.ledSolve(ledS({}));
  const c = r.typ;
  close(c.T, 25 + 250 * c.I * c.vf, 0.02, 'Tj fixed point');
  const cold = LM.ledSolve(ledS({ rth: 0, taNom: 25 })).typ, hot = LM.ledSolve(ledS({ rth: 0, taNom: 85, iT: 0.018 }));
  // same resistor, hotter ambient: Vf falls by TC per kelvin at fixed current, so the current rises
  assert.ok(hot.typ.vf < cold.vf);
  const k = LM.ledKit(ledS({ rth: 0 }));
  close(k.vfL(0.018, 0, 85) - k.vfL(0.018, 0, 25), -2.5e-3 * 60, 1e-12, 'tempco');
});
test('led: corners bracket the typical current and the Monte Carlo (3 sigma) lies inside the corners, seeded', () => {
  const r = LM.ledSolve(ledS({}));
  assert.ok(r.mn.I < r.typ.I && r.typ.I < r.mx.I);
  assert.ok(r.mc.lo >= r.mn.I * 0.999 && r.mc.hi <= r.mx.I * 1.001, `${r.mc.lo} ${r.mc.hi} vs ${r.mn.I} ${r.mx.I}`);
  const r2 = LM.ledSolve(ledS({}));
  assert.equal(r2.mc.med, r.mc.med);
  // a sink holds the current: the spread is the reference and sense tolerance, far below the resistor's
  const s = LM.ledSolve(ledS({ driver: 'sink' }));
  assert.ok(s.spread < 0.1 && r.spread > 0.3, `${s.spread} ${r.spread}`);
  // sink current = Vref / Rs (E96 sense resistor)
  near(s.typ.I, 0.5 / s.d.rs, 1e-9, 'sink current');
});
test('led: headroom rule, resistor rating at 70 C, flicker line (IEEE 1789)', () => {
  const r = LM.ledSolve(ledS({ n: 3, vsMin: 10.8 }));
  const chk = n => r.checks.find(c => c.label.startsWith(n));
  assert.ok(chk('Headroom'));
  assert.equal(LM.derF(70), 1); assert.equal(LM.derF(155), 0); near(LM.derF(112.5), 0.5, 1e-12, 'derating');
  const lo = LM.ledSolve(ledS({ fpwm: 500 }));
  assert.equal(lo.checks.find(c => c.label.startsWith('PWM')).st, 'warn');
  assert.equal(LM.ledSolve(ledS({ fpwm: 1250 })).checks.find(c => c.label.startsWith('PWM')).st, 'ok');
});
test('led: the band gap written on the placed LED is Vj - 3 Vt - T TC (white 18 mA: 3.6 eV)', () => {
  const r = LM.ledSolve(ledS({}));
  const eg = LM.ledEg(r);
  assert.ok(eg > 3.4 && eg < 3.8, String(eg));
  close(eg, (r.typ.vf - r.typ.I * 2) - 3 * VT27 - 300.15 * -2.5e-3, 1e-12, 'eg');
});

test('led: the placed circuit simulated with bspice agrees with the calculator at every corner and shows the right tempco', sim, () => {
  const r = LM.ledSolve(ledS({}));
  for (let ci = 0; ci < 3; ci++) {
    const c = r.C[ci], doc = build(LP.ledOps(r, c, [4, 4]), 'led' + ci);
    noFaults(doc, 'led' + ci);
    const j = opAll(save(doc, 'led' + ci));
    const v = Object.fromEntries(j.net_names.map((n, i) => [n.toLowerCase(), j.node_v[i]]));
    const vs = Object.values(v);
    // the string drop = V1 - V(after R): find the node voltages around the resistor
    const e = LP.ledEngine(r, c), cp = LP.cornerParts(r, c);
    const vtop = Math.max(...vs), vmid = vs.filter(x => x < vtop - 1e-6 && x > 0.1).sort((a, b) => b - a)[0];
    const Isim = (vtop - vmid) / cp.R;
    near(Isim, e.I, 0.01, `corner ${ci} current: bspice against the engine law`);
    near(Isim, c.I, 0.04, `corner ${ci} current: bspice against the calculator`);
  }
});

test('led: with the eg written the simulated Vf falls with temperature like the datasheet (-2.5 mV/K)', sim, () => {
  const r = LM.ledSolve(ledS({ rth: 0.001 }));
  const vfAt = ta => {
    const c = { ...r.C[1], ta }, doc = build(LP.ledOps(r, c, [4, 4]), 'tc' + ta);
    const j = opAll(save(doc, 'tc' + ta)), vs = j.node_v.slice().sort((a, b) => b - a);
    return { vtop: vs[0], vmid: vs[1], I: (vs[0] - vs[1]) / LP.cornerParts(r, c).R };
  };
  const a = vfAt(25), b = vfAt(85);
  // string voltage = V1 - I R: falls with temperature, by about N * TC * dT at fixed current
  const dv = (a.vtop - a.I * LP.cornerParts(r, r.C[1]).R) - (b.vtop - b.I * LP.cornerParts(r, r.C[1]).R);
  assert.ok(a.I < b.I, 'the current rises when hot (Vf falls), the datasheet direction');
  void dv;
  const R = LP.cornerParts(r, r.C[1]).R, dVf = -R * (b.I - a.I) / 3;
  assert.ok(dVf < -0.12 && dVf > -0.19, `Vf change over 60 K ${dVf} V (datasheet -2.5 mV/K = -0.15 V; with the default 1.11 eV band gap it would be positive)`);
});

/* ================================================================ heatsink and junction */
const thS = over => ({ ...TM.thDefaults(), ...over });
test('thermal: modified Bessel functions against Abramowitz and Stegun table 9.8', () => {
  near(TM.bI0(1), 1.2660658778, 2e-7, 'I0(1)'); near(TM.bI1(1), 0.5651591040, 3e-7, 'I1(1)');
  near(TM.bK0(1), 0.4210244382, 2e-7, 'K0(1)'); near(TM.bK1(1), 0.6019072302, 2e-7, 'K1(1)');
  near(TM.bK0(3), 0.0347395044, 2e-6, 'K0(3)'); near(TM.bI0(5), 27.2398718236, 2e-7, 'I0(5)');
});
test('thermal: the series ladder Tj = Ta + P (θJC + θCS + θSA) on a forced-air heatsink, JEDEC JESD51-1', () => {
  const T = thS({ cool: 'forced', v: 2, vref: 2, rv: 1.2, others: [], p: 10, ta: 30, rise: 0, tim: 'typed', rcsT: 0.5, rjc: 0.9 });
  const r = TM.thSolveAll(T);
  near(r.tj, 30 + 10 * (0.9 + 0.5 + 1.2), 1e-9, 'Tj');
  near(r.s.ts, 30 + 10 * 1.2, 1e-9, 'Ts'); near(r.tc, 30 + 10 * (1.2 + 0.5), 1e-9, 'Tc');
  // θSA falls as 1/sqrt(v): 4 m/s is 1.2 / sqrt(2)
  near(TM.thSolveAll({ ...T, v: 4 }).s.th, 1.2 / Math.SQRT2, 1e-9, 'θSA at 4 m/s');
  // power limit: Tj reaches the design limit at P = (Tj - Ta) / total θ
  near(r.pLim, (125 - 30) / 2.6, 1e-6, 'power limit');
});
test('thermal: natural-convection θSA follows (ΔT/75)^-0.25 at the working rise, self-consistent', () => {
  const r = TM.thSolveAll(thS({ others: [], p: 20, ta: 25, rise: 0 }));
  const dT = 20 * r.s.th; near(r.s.th, 3.0 * Math.pow(75 / dT, 0.25), 1e-6, 'θSA');
  assert.ok(r.s.th > 3.0 === (dT < 75));
});
test('thermal: interface θCS = t / (k A) + Rc / A (grease 25 µm, 0.8 W/mK, 1.1 cm²: 0.42 °C/W)', () => {
  const r = TM.thSolveAll(thS({ tim: 'grease', timA: 1.1e-4 }));
  near(r.rcs, 25e-6 / (0.8 * 1.1e-4) + 0.15e-4 / 1.1e-4, 1e-9, 'θCS'); near(r.rcs, 0.42, 0.01, 'about 0.42');
  assert.ok(TM.thSolveAll(thS({ tim: 'pad', timT: 230e-6, timK: 1.6 })).rcs > r.rcs);
});
test('thermal: Foster stack: Zth(tp) -> θJC for a long pulse, and the datasheet duty form bounds the periodic steady state', () => {
  const r = TM.thSolveAll(thS({}));
  near(r.K.zSum(r.T.fos, 100), r.rjc, 1e-9, 'Zth long');
  const P = thS({ load: 'pulse', ppk: 60, tp: 5e-3, per: 50e-3, others: [] }), q = TM.thSolveAll(P);
  const D = 0.1, ds = D * q.rjc + (1 - D) * q.K.zSum(q.T.fos, 5e-3);   // datasheet D Rth + (1 - D) Zth(tp)
  const ours = q.K.zPer(q.T.fos, 5e-3, 50e-3);
  near(ours, ds, 0.06, 'Zth(tp, D) against the datasheet form'); assert.ok(q.tjPk > q.tjLo);
});
test('thermal: PCB copper: more area, more layers, more vias and thicker copper all lower θ, and the fin saturates', () => {
  const th = o => TM.thSolveAll(thS({ mount: 'pcb', pkg: 'D2PAK', others: [], p: 2.5, ...o })).s.th;
  assert.ok(th({ pcbA: 20e-4 }) < th({ pcbA: 6.45e-4 }));
  assert.ok(th({ oz: 2 }) < th({ oz: 1 }) && th({ layers: 4 }) < th({ layers: 2 }) && th({ vias: 25 }) < th({ vias: 0 }));
  const a = th({ pcbA: 100e-4, pcbA2: 100e-4 }), b = th({ pcbA: 400e-4, pcbA2: 400e-4 });
  assert.ok(a / b < 1.5, `saturation ${a} ${b}`);
  assert.ok(th({}) > 20 && th({}) < 80, `D2PAK on 6.45 cm2: ${th({})} C/W, the datasheet range`);
});
test('thermal: the placed thermal network simulated with bspice gives the steady Tj and the Tj at the warm-up time constant', sim, () => {
  const r = TM.thSolveAll(thS({ cool: 'forced', others: [{ n: 'D2', p: 4, rjc: 1.6, rcs: 0.4, tj: 175, on: 1 }], p: 10, ta: 30, rise: 5 }));
  const doc = build(TPL.thOps(r, [4, 4]), 'th1'); noFaults(doc, 'th1');
  const j = opAll(save(doc, 'th1')), i = j.net_names.findIndex(n => n.toLowerCase() === 'tj');
  assert.ok(i >= 0, j.net_names.join());
  near(j.node_v[i], TPL.thNetwork(r).tj, 2e-4, 'Tj steady, bspice against the network sum'); near(j.node_v[i], r.s.tj, 2e-4, 'Tj steady, against the calculator');
});

/* ================================================================ dB, levels and RF budget */
const dbS = over => { const a = DM.dbDefaults(); return { ...a, ...over, lv: { ...a.lv, ...(over?.lv ?? {}) }, rt: { ...a.rt, ...(over?.rt ?? {}) }, nz: { ...a.nz, ...(over?.nz ?? {}) }, lk: { ...a.lk, ...(over?.lk ?? {}) }, adc: { ...a.adc, ...(over?.adc ?? {}) }, mm: { ...a.mm, ...(over?.mm ?? {}) } }; };
test('db: dBm, dBW, dBV, dBu, dBuV into 50 ohm (0 dBm = 223.6 mV rms, dBuV = dBm + 107; 0 dBu = 0.7746 V)', () => {
  const r = DM.dbSolveAll(dbS({ lv: { x: 0, unit: 'dBm', z: 50, wave: 'sine' } }));
  near(r.V, 0.223606798, 1e-8, 'Vrms'); close(r.lvl.dBV, -13.0103, 1e-4, 'dBV'); close(r.lvl.dBuV, 106.9897, 1e-4, 'dBuV = dBm + 107');
  near(DM.toVrms('dBu', 0, 600, 1), 0.7745966692, 1e-9, '0 dBu'); close(r.lvl.dBm - DM.dbSolveAll(dbS({ lv: { x: 0, unit: 'dBm', z: 75 } })).lvl.dBmV + 48.75, 0, 0.02, 'in 75 ohm: dBmV = dBm + 48.75');
  near(r.lvl.Vpp, 2 * Math.SQRT2 * r.V, 1e-12, 'Vpp of a sine');
  near(DM.dbSolveAll(dbS({ lv: { x: 1, unit: 'Vpp', z: 50, wave: 'square' } })).V, 0.5, 1e-12, 'square: Vpp / 2');
});
test('db: Friis noise figure and cascaded IIP3 against hand values (a 10 dB gain, 2 dB NF LNA before a 10 dB NF stage)', () => {
  const c = DM.chainOf([{ g: 10, nf: 2, oip3: 20, on: 1 }, { g: 0, nf: 10, oip3: Infinity, on: 1 }], -60, 1e6);
  // F = F1 + (F2 - 1) / G1 = 1.5849 + 9 / 10 = 2.4849 = 3.953 dB
  close(c.NF, 10 * Math.log10(10 ** 0.2 + (10 - 1) / 10), 1e-9, 'Friis'); close(c.NF, 3.953, 0.001, 'NF dB');
  // IIP3 of the chain is the first stage's (the second has infinite OIP3): 20 - 10 = 10 dBm
  close(c.IIP3, 10, 1e-9, 'IIP3'); close(c.Gd, 10, 1e-9, 'gain');
  // a passive 6 dB pad: NF = loss
  close(DM.chainOf([{ g: -6, nf: 6, oip3: Infinity }], -50, 1e6).NF, 6, 1e-9, 'NF of a pad = its loss');
  // SFDR = 2/3 (IIP3 - noise floor in dBm)
  const w = DM.chainOf([{ g: 10, nf: 2, oip3: 20 }], -60, 1e6); close(w.sfdr, 2 / 3 * (w.IIP3 - (w.N0 + w.NF)), 1e-9, 'SFDR');
});
test('db: noise floor -174 dBm/Hz + 10 log B, free-space path loss, ADC SNR 6.02 N + 1.76, mismatch of 75 + j25 in 50 ohm', () => {
  const r = DM.dbSolveAll(dbS({ nz: { bw: 1e6, tK: 290, snr: 10, src: 'typed', nf: 0 } }));
  close(r.NB, -173.98 + 60, 0.02, 'noise floor -114 dBm in 1 MHz'); close(r.sens, r.NB + 10, 1e-9, 'sensitivity = floor + SNR');
  close(r.fspl, 32.44 + 20 * Math.log10(2) + 20 * Math.log10(868), 0.01, 'FSPL 2 km 868 MHz (32.44 + 20 log d_km + 20 log f_MHz)');
  close(r.snrQ, 6.02 * 12 + 1.76, 1e-9, '12-bit ideal SNR');
  close(r.snrJ, -20 * Math.log10(2 * Math.PI * 30e6 * 1e-12), 1e-9, 'jitter SNR');
  const m = DM.dbSolveAll(dbS({ mm: { r: 75, x: 25 } })).mm;                      // Γ = (Z - Z0) / (Z + Z0), Z0 = 50
  near(m.g, Math.hypot((75 - 50) * (75 + 50) + 25 * 25, 2 * 25 * 50) / ((125) ** 2 + 625), 1e-12, '|Γ|');
  close(m.vswr, (1 + m.g) / (1 - m.g), 1e-12, 'VSWR'); close(m.ml, -10 * Math.log10(1 - m.g * m.g), 1e-12, 'mismatch loss');
  close(DM.dbSolveAll(dbS({ rt: { db: 6.0206, kind: 'v' } })).ratio, 2, 1e-4, '6.02 dB = x2 in voltage'); close(DM.dbSolveAll(dbS({ rt: { a: -10, b: -10 } })).sumInc, -6.9897, 1e-3, 'two equal levels add 3.01 dB');
});
test('db: the Verify rows agree where they are simulated (no warn on the level, chain and divider rows)', () => {
  const rows = DP.dbVerify(DM.dbSolveAll(dbS({})));
  for (const k of ['Level into', 'Chain gain', 'Divider ratio']) { const x = rows.find(q => q.check.startsWith(k)); assert.ok(x && x.st === 'ok', JSON.stringify(x)); assert.ok(!/–/.test(x.sim), x.sim); }
});
test('db: the placed level generator, matched chain and mismatch circuit simulated with bspice', sim, () => {
  const r = DM.dbSolveAll(dbS({ lv: { x: -10, unit: 'dBm', z: 50, wave: 'sine' }, mm: { r: 75, x: 25 } }));
  // level: transient rms of the load voltage
  let doc = build(DP.levelOps(r, [4, 4]), 'lv'); noFaults(doc, 'lv');
  const f = save(doc, 'lv'), o = path.join(work, 'lv.csv');
  run(['tran', f, '--stop', '0.01', '--max-step', '1e-6', '--out', o]);
  const L = fs.readFileSync(o, 'utf8').trim().split(/\r?\n/), h = L[0].match(/"[^"]*"|[^,]+/g).map(x => x.replace(/"/g, '').toLowerCase()), ci = h.findIndex(x => x.startsWith('v(load') || x === 'v load' || x.includes('v load')), rows = L.slice(1).map(l => l.split(',').map(Number));
  const tt = rows.map(x => x[0]), vv = rows.map(x => x[ci]); let ss = 0, n = 0; for (let k = 1; k < tt.length; k++) if (tt[k] > 0.002) { ss += vv[k] * vv[k] * (tt[k] - tt[k - 1]); n += tt[k] - tt[k - 1]; }
  near(Math.sqrt(ss / n), r.V, 0.01, 'rms of the load, bspice');
  // chain: gain from AC
  doc = build(DP.chainOps(r, [4, 4]), 'ch'); noFaults(doc, 'ch');
  const ac = json(run(['ac', save(doc, 'ch'), '--source', 'V1', '--fstart', '1e5', '--fstop', '1e7', '--ppd', '5', '--out', 'json']));
  const so = ac.series.find(x => x.name.toLowerCase().includes('out')), si = ac.series.find(x => x.name.toLowerCase().includes('in'));
  close(so.mag_db[3] - si.mag_db[3] , r.ch.Gd, 0.02, 'chain gain bspice: V(OUT) / V(IN) is the transducer gain');
  // mismatch: |V load| / |Vs| = |ZL / (ZL + Z0)|
  doc = build(DP.mismatchOps(r, [4, 4]), 'mm'); noFaults(doc, 'mm');
  const am = json(run(['ac', save(doc, 'mm'), '--source', 'V1', '--fstart', '9e7', '--fstop', '1.1e8', '--ppd', '200', '--out', 'json']));
  const sl = am.series.find(x => x.name.toLowerCase().includes('load')); let k = am.f.findIndex(x => x >= 1e8); if (k <= 0) k = 1;
  const u = Math.log(1e8 / am.f[k - 1]) / Math.log(am.f[k] / am.f[k - 1]), got = sl.mag_db[k - 1] + u * (sl.mag_db[k] - sl.mag_db[k - 1]);
  close(got, 20 * Math.log10(Math.hypot(75, 25) / Math.hypot(125, 25)), 0.02, 'divider ratio bspice');
  close(got, 20 * Math.log10(Math.hypot(1 + r.mm.gr, r.mm.gi) / 2), 0.02, 'divider ratio from the calculator Γ');
});

test('db: the placed chain run with the Noise analysis gives the chain noise figure and the gain (Friis, matched pads, noiseless blocks and termination)', sim, () => {
  for (const [name, over] of [['all five stages', {}], ['a passive pad alone (NF = loss)', { chain: DM.dbDefaults().chain.map((x, i) => ({ ...x, on: i === 0 ? 1 : 0 })) }], ['an LNA with a 0.9 dB NF', { chain: DM.dbDefaults().chain.map((x, i) => ({ ...x, on: i === 1 ? 1 : 0 })) }]]) {
    const r = DM.dbSolveAll(dbS(over)), doc = build(DP.noiseChainOps(r, [4, 4]), 'nz'); noFaults(doc, 'nz');
    const f = save(doc, 'nz'), j = json(run(['noise', f, '--output', 'OUT', '--source', 'V1', '--fstart', '1e5', '--fstop', '1e7', '--ppd', '5', '--out', 'json']));
    close(DP.noiseFigureOf(j.contribs, 0), r.ch.NF, 0.01, `${name}: NF from the Noise analysis`);
    close(20 * Math.log10(j.gain[0]) + 6.0206, r.ch.Gd, 0.02, `${name}: gain (source divider added back)`);
  }
});

/* ---- LED: every driver, every corner, the three corners at once, the supply sweep and the Monte Carlo, all placed and run with bspice */
const partI = (j, id) => j.pin_i[j.part_ids.indexOf(id)][0];
test('led: resistor, current sink (op-amp + NMOS) and CC regulator placed at every corner: bspice current against the engine law and the calculator', sim, () => {
  for (const driver of ['res', 'sink', 'ccr']) {
    const r = LM.ledSolve(ledS({ driver }));
    for (let ci = 0; ci < 3; ci++) {
      const c = r.C[ci], doc = build(LP.ledOps(r, c, [4, 4]), `drv${driver}${ci}`); noFaults(doc, `drv${driver}${ci}`);
      const I = partI(opAll(save(doc, `drv${driver}${ci}`)), 'D_LED1'), e = LP.ledEngine(r, c);
      near(I, e.I, 0.01, `${driver} corner ${ci}: bspice against the engine law`); if (!(driver === 'ccr' && c.drop)) near(I, c.I, 0.04, `${driver} corner ${ci}: bspice against the calculator`); else assert.ok(I > c.I, 'the ideal source does not drop out, the calculator does');
      if (driver !== 'res') assert.ok(Math.abs(e.vf - c.vf) < 0.03, `Vf ${e.vf} ${c.vf}`);
    }
  }
});
test('led: Run corners places the three corners side by side and each current is inside its limits', sim, () => {
  for (const driver of ['res', 'sink']) {
    const r = LM.ledSolve(ledS({ driver })), doc = build(LP.cornerOps(r, [4, 4]), 'c3' + driver); noFaults(doc, 'c3' + driver);
    const j = opAll(save(doc, 'c3' + driver));
    ['_MIN', '_TYP', '_MAX'].forEach((s, i) => near(partI(j, 'D_LED1' + s), r.C[i].I, 0.04, `${driver} ${s}`));
  }
});
test('led: Sweep supply: the DC sweep of the placed circuit follows the calculator I(Vs) curve (resistor and sink)', sim, () => {
  for (const driver of ['res', 'sink']) {
    const r = LM.ledSolve(ledS({ driver })), doc = build(LP.ledOps(r, r.C[1], [4, 4]), 'sw' + driver), f = save(doc, 'sw' + driver);
    const j = json(run(['dc', f, '--source', 'V_LED', '--start', '11', '--stop', '14', '--step', '1', '--out', 'json'])), s = j.series.find(x => x.name === 'I(D_LED1)');
    assert.ok(s, j.series.map(x => x.name).join());
    const vs = [11, 12, 13, 14];
    s.values ??= s.y; vs.forEach((v, k) => near(s.values[k] ?? s.data?.[k], r.K.drv(driver, v, 0, 25, r.K.tfOf(0), r.d).I, 0.05, `${driver} at ${v} V`));
  }
});
test('led: Monte Carlo with tol on the parts: the Tolerance analysis of the placed circuit matches the calculator spread (mean 1 %, sigma 15 %)', sim, () => {
  for (const driver of ['res', 'sink']) {
    const r = LM.ledSolve(ledS({ driver })), mc = LM.ledMcPlaced(r), doc = build(LP.ledOps(r, r.C[1], [4, 4], { mc: true }), 'mc' + driver), f = save(doc, 'mc' + driver);
    const o = json(run(['app', '--file', f, 'tolerance', 'op', '--mode', 'mc', '--runs', '400', '--seed', '1', '--measurements', JSON.stringify([{ name: 'I', kind: 'value', signal: 'I(D_LED1)' }])])), m = o.measurements[0];
    near(m.mean, mc.mean, 0.02, `${driver} mean`); near(m.sigma, mc.sigma, 0.15, `${driver} sigma`);
    assert.ok(m.min > mc.lo * 0.85 && m.max < mc.hi * 1.15, `${m.min} ${m.max} vs ${mc.lo} ${mc.hi}`);
  }
});

/* ---- heatsink: θCS link, Apply θ, the heatsink spec text */
test('thermal: θCS is linked (Simple rcs <-> Advanced rcsT, typed interface by default) and choosing an interface gives its θCS to the Simple view', () => {
  const d = byId('thermal'), a = d.advanced.defaults();
  assert.ok(d.advanced.links.some(l => l.simple === 'rcs' && l.adv === 'rcsT')); assert.equal(a.tim, 'typed');
  near(TM.thSolveAll({ ...a, rcsT: 0.8 }).rcs, 0.8, 1e-12, 'typed θCS');
  const p = TM.timPatch(a, 'grease'); near(p.rcsT, 0.4205, 0.001, 'grease θCS'); near(TM.thSolveAll({ ...a, ...p }).rcs, p.rcsT, 1e-9, 'the same θCS in the model');
});
test('thermal: Apply θ writes rth_jc, rth_ca, tamb and cth that make the engine self-heating reproduce the calculator Tj (op run with bspice)', sim, () => {
  const r = TM.thSolveAll(thS({ cool: 'forced', others: [], p: 10, ta: 30, rise: 5 })), k = TM.thetaKeys(r);
  near(k.rth_jc + k.rth_ca, (r.s.tj - r.tain) / r.pAvg, 1e-3, 'θJA = (Tj - Ta) / P'); assert.ok(TM.SELFHEAT_TYPE.test('nmos') && !TM.SELFHEAT_TYPE.test('res'));
  const I = 4, mk = p => build([{ op: 'add', part: { type: 'idc', id: 'I1', pins: [[4, 4], [4, 8]], p: { i: I } } }, { op: 'add', part: { type: 'diode', id: 'D1', pins: [[8, 4], [8, 8]], p } },
    { op: 'wire', a: [4, 4], b: [8, 4] }, { op: 'wire', a: [4, 8], b: [6, 8] }, { op: 'wire', a: [6, 8], b: [8, 8] }, { op: 'add', part: { type: 'gnd', id: 'G1', pins: [[6, 8]] } }], 'ah');
  const vf = p => { const j = opAll(save(mk(p), 'ah' + Math.round(Math.random() * 1e6))); return Math.max(...j.node_v); };
  const hot = vf({ rth_jc: k.rth_jc, rth_ca: k.rth_ca, tamb: k.tamb }), tj = k.tamb + I * hot * (k.rth_jc + k.rth_ca);
  near(vf({ temp: tj }), hot, 5e-4, 'Vf with the self-heating keys = Vf at Tj = Ta + P θ (the fixed point)');
  assert.ok(Math.abs(vf({ temp: k.tamb }) - hot) > 5e-3, 'the keys do move Vf');
});

/* ================================================================ the measurements each place-and-run button adds (0.8.1): run the analysis of the open, then its measurements, as the app does */
const msOf = open => JSON.stringify(open.measurements.map(m => { const { args, ...rest } = m; return { ...rest, ...(args ?? {}) }; }));
function measureOpen(file, open) {
  const a = open.analysis.args, k = open.analysis.kind;
  const simCmd = k === 'op' ? 'simulate op' : k === 'tran' ? `simulate tran --stop ${a.stop} --max-step ${a.maxStep}` : `simulate ac --source ${a.source} --f-start ${a.fStart} --f-stop ${a.fStop} --pts-per-dec ${a.ppd}`;
  let out; try { out = execFileSync(EXE, ['app', '--file', file, '--scratch', 'batch', '-'], { env, encoding: 'utf8', timeout: 60000, input: `${simCmd}\n{"tool":"measure","args":{"measurements":${msOf(open)}}}\n`, stdio: ['pipe', 'pipe', 'pipe'], maxBuffer: 1 << 28 }); } catch (e) { out = (e.stdout || '') + (e.stderr || ''); }
  const line = out.split('\n').find(l => l.startsWith('{"line":2'));
  assert.ok(line, out.slice(0, 800));
  const res = JSON.parse(line).result.results;
  console.log('# ' + res.map(x => `${x.name}: ${x.value} [${x.min ?? ''}, ${x.max ?? ''}] ${x.pass ? 'PASS' : 'FAIL'}`).join(' | '));
  return res;
}
const allPass = (res, what) => assert.ok(res.length > 0 && res.every(x => x.pass), what + ' ' + JSON.stringify(res));

test('measurements: the thermal network reads Tj and the heatsink node against the calculator for every mounting', sim, () => {
  for (const [name, over] of [['sink', { cool: 'forced', others: [{ n: 'D2', p: 4, rjc: 1.6, rcs: 0.4, tj: 175, on: 1 }], p: 10, ta: 30, rise: 5 }], ['default', {}], ['air', { mount: 'air' }], ['pcb', { mount: 'pcb' }]]) {
    const r = TM.thSolveAll(thS(over)), doc = build(TPL.thOps(r, [4, 4]), 'thm-' + name); noFaults(doc, 'thm-' + name);
    const open = TPL.thOpen(r); console.log('# thermal ' + name + ' mount ' + r.T.mount + ' measurements ' + open.measurements.length);
    allPass(measureOpen(save(doc, 'thm-' + name), open), 'thermal ' + name);
  }
});
test('measurements: dB level (rms and peak), matched chain gain and mismatch divider ratio read the calculator', sim, () => {
  const r = DM.dbSolveAll(dbS({ lv: { x: -10, unit: 'dBm', z: 50, wave: 'sine' }, mm: { r: 75, x: 25 } }));
  for (const [name, ops, open] of [['lv', DP.levelOps(r, [4, 4]), DP.levelOpen(r)], ['ch', DP.chainOps(r, [4, 4]), DP.chainOpen(r)], ['mm', DP.mismatchOps(r, [4, 4]), DP.mismatchOpen(r)]]) {
    const doc = build(ops, name + 'm'); noFaults(doc, name + 'm');
    allPass(measureOpen(save(doc, name + 'm'), open), 'db ' + name);
  }
  for (const mm of [{ r: 50, x: 0 }, { r: 20, x: -30 }, { r: 200, x: 80 }]) {
    const q = DM.dbSolveAll(dbS({ mm })), doc = build(DP.mismatchOps(q, [4, 4]), 'mmx'); allPass(measureOpen(save(doc, 'mmx'), DP.mismatchOpen(q)), 'mismatch ' + JSON.stringify(mm));
  }
});
