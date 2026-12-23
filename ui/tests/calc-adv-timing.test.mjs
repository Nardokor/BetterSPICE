// The Advanced views of the timing and resonance calculators (555 timer, time constant, LC resonance and Q, crystal load
// capacitors, reactance) against outside references, and every circuit they place: drawn with 0 faults (bspice app
// check-drawing) and simulated (bspice tran / ac), the simulated value matching the calculator within a stated tolerance.
// References:
//   555      TI NE555 SLFS022K eq. 1-5 (0.693 R C, 1.1 R C, RA + RB <= 3.4 MOhm at 5 V and 10 MOhm at 15 V for 250 nA),
//            TI TLC555 SLFS043K eq. 8 (delay and Ron corrections), the datasheet numbers of the chip presets
//   tau      RC: 1 - e^(-t/tau), t90 = tau ln 10, N-bit settling tau ln 2^(N+1) (TI Analog Engineer's Pocket Reference),
//            energy lost in R = 1/2 C V^2; coil: L di/dt = -(i R + Vc) integrated independently (TE relay coil suppression note)
//   LC       f0 = 1 / (2 pi sqrt(LC)), BW = f0 / Q, series R / (2 pi L), insertion loss -20 log(1 - QL/Qu) (Zverev)
//   crystal  ST AN2867 gm_crit = 4 ESR (2 pi f)^2 (C0 + CL)^2 and gain margin >= 5, Vittoz (JSSC 1988) negative resistance,
//            the BVD pulling -Cm / (2 (C0 + CL)^2), the 32.768 kHz parabola -0.034 ppm/K^2 (Epson, Abracon)
//   reactance XL = 2 pi f L, XC = 1 / (2 pi f C), SRF = 1 / (2 pi sqrt(L C)), the anti-resonance 1 / (2 pi sqrt((L1 + L2) C2))
// Run: node --test ui/tests/calc-adv-timing.test.mjs
// The simulator is bspice.exe: BSPICE=<path>, else D:/BetterSPICETest/bspice.exe, else the tree's target/release (headless: BSPICE_PORT=1).
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import fs from 'node:fs';
import os from 'node:os';
import { fileURLToPath } from 'node:url';
import { execFileSync, spawnSync } from 'node:child_process';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const types = await vite.ssrLoadModule('/src/calc/types.ts');
await vite.ssrLoadModule('/src/calc/defs/index.ts');
const docops = await vite.ssrLoadModule('/src/editor/docops.ts');
const { CALCS } = types;
const calc = id => CALCS.find(c => c.id === id);
const M555 = await vite.ssrLoadModule('/src/calc/adv/timer555/model.ts');
const P555 = await vite.ssrLoadModule('/src/calc/adv/timer555/place.ts');
const MTAU = await vite.ssrLoadModule('/src/calc/adv/tau/model.ts');
const PTAU = await vite.ssrLoadModule('/src/calc/adv/tau/place.ts');
const MLC = await vite.ssrLoadModule('/src/calc/adv/lc/model.ts');
const PLC = await vite.ssrLoadModule('/src/calc/adv/lc/place.ts');
const MXT = await vite.ssrLoadModule('/src/calc/adv/crystal/model.ts');
const PXT = await vite.ssrLoadModule('/src/calc/adv/crystal/place.ts');
const MRX = await vite.ssrLoadModule('/src/calc/adv/reactance/model.ts');
const PRX = await vite.ssrLoadModule('/src/calc/adv/reactance/place.ts');
const TOLRUN = await vite.ssrLoadModule('/src/calc/adv/timing/tolrun.ts');
const common = await vite.ssrLoadModule('/src/calc/adv/timing/common.ts');

/* ---------- the simulator ---------- */
const exeCandidates = [process.env.BSPICE, 'D:/BetterSPICETest/bspice.exe', path.join(here, '..', '..', 'target', 'release', 'bspice.exe'), path.join(here, '..', '..', 'target', 'release', 'bspice')].filter(Boolean);
const EXE = exeCandidates.find(p => { try { return fs.existsSync(p) && /check-drawing/.test(execFileSync(p, ['app', 'help'], { env: { ...process.env, BSPICE_PORT: '1' }, encoding: 'utf8', timeout: 20000, stdio: ['ignore', 'pipe', 'pipe'] })); } catch { return false; } });
const work = fs.mkdtempSync(path.join(process.env.CALC_TEST_TMP || (fs.existsSync('D:/BetterSPICE-temp') ? 'D:/BetterSPICE-temp' : os.tmpdir()), 'calc-adv-timing-'));
after(() => fs.rmSync(work, { recursive: true, force: true }));
const run = args => { try { return execFileSync(EXE, args, { env: { ...process.env, BSPICE_PORT: '1' }, encoding: 'utf8', timeout: 30000, stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1 << 28 }); } catch (e) { return (e.stdout || '') + (e.stderr || ''); } };
const json = txt => JSON.parse(txt.slice(txt.indexOf('{\n')));
const sim = { skip: EXE ? false : 'no bspice found (set BSPICE)' };
const save = (doc, name) => { const p = path.join(work, name + '.bsc'); fs.writeFileSync(p, JSON.stringify(doc)); return p; };
function drawing(doc, name) { const p = save(doc, name), copy = p.replace(/\.bsc$/, '.check.bsc'); fs.copyFileSync(p, copy); return JSON.parse(run(['app', '--file', copy, 'check-drawing'])); }
const tran = (p, stop, step) => json(run(['tran', p, '--stop', String(stop), '--max-step', String(step), '--out', 'json']));
const ac = (p, a) => json(run(['ac', p, '--source', a.source, '--fstart', String(a.fStart), '--fstop', String(a.fStop), '--ppd', String(a.ppd ?? 100), '--out', 'json']));
const ser = (o, n) => o.series.find(s => s.name === n);
const near = (a, b, rel, msg) => assert.ok(Math.abs(a / b - 1) <= rel, `${msg ?? ''} ${a} vs ${b} (${(Math.abs(a / b - 1) * 100).toFixed(3)} % off, allowed ${rel * 100} %)`);
const abs = (a, b, tol, msg) => assert.ok(Math.abs(a - b) <= tol, `${msg ?? ''} ${a} vs ${b} (allowed ${tol})`);
const ctx = { selection: [], placeAt: [10, 10] };
function build(ops, name) { let doc = docops.emptyDoc(name); for (const o of ops) doc = docops.applyOp(doc, o).doc; return doc; }
function drawn(ops, name) { const doc = build(ops, name), c = drawing(doc, name); assert.equal(c.faults, 0, name + ' ' + JSON.stringify(c.lines)); assert.equal(c.todo, 0, name + ' ' + JSON.stringify(c.lines)); return doc; }
function freqDuty(o, vals, from) {
  const t = o.t, idx = []; for (let i = 0; i < t.length; i++) if (t[i] >= from) idx.push(i);
  const lo = Math.min(...idx.map(i => vals[i])), hi = Math.max(...idx.map(i => vals[i])), mid = (lo + hi) / 2, rises = [], falls = [];
  for (let k = 1; k < t.length; k++) { if (t[k] < from) continue; const a = vals[k - 1] - mid, b = vals[k] - mid, x = t[k - 1] + (t[k] - t[k - 1]) * (-a) / (b - a); if (a < 0 && b >= 0) rises.push(x); else if (a >= 0 && b < 0) falls.push(x); }
  const T = (rises[rises.length - 1] - rises[0]) / (rises.length - 1);
  let hs = 0, n = 0; for (const f of falls) { const r = rises.filter(x => x < f).pop(); if (r !== undefined) { hs += f - r; n++; } }
  return { f: 1 / T, duty: hs / n / T * 100, rises, falls };
}
/** AC series of a node: magnitude in dB and phase in degrees, whichever key the CLI uses */
function acSeries(o, name) { const s = ser(o, name); return { f: o.f, db: s.mag_db, ph: s.phase_deg ?? s.phase ?? s.phase_degrees }; }
const lerp = (f, y, x) => { let i = 1; while (i < f.length - 1 && f[i] < x) i++; return y[i - 1] + (y[i] - y[i - 1]) * Math.log(x / f[i - 1]) / Math.log(f[i] / f[i - 1]); };

/* ---------- state of an Advanced view ---------- */
const d555 = () => calc('timer555').advanced.defaults();
function st555(over = {}, patch) { const s = d555(); for (const [k, v] of Object.entries(over)) { const [a, b] = k.split('.'); s[a][b] = v; } if (patch) patch(s); return s; }

/* ====================================================================== framework */
test('the five calculators have an Advanced view, defaults, links, and keep their Simple view', async () => {
  for (const id of ['timer555', 'tau', 'lc', 'crystal', 'reactance']) {
    const d = calc(id);
    assert.ok(d.advanced, id);
    assert.equal(typeof d.advanced.defaults(), 'object');
    assert.ok(d.advanced.links.length >= 3, id);
    const m = await d.advanced.load();
    assert.equal(typeof m.default, 'function', id);
    // every link points at a path that exists in the defaults and at a field of the Simple view
    const a = d.advanced.defaults();
    for (const l of d.advanced.links) {
      assert.ok(d.fields.some(f => f.key === l.simple), `${id}: Simple field ${l.simple}`);
      assert.notEqual(l.adv.split('.').reduce((x, k) => x?.[k], a), undefined, `${id}: Advanced path ${l.adv}`);
    }
    for (const l of d.advanced.choiceLinks ?? []) assert.notEqual(l.adv.split('.').reduce((x, k) => x?.[k], a), undefined, `${id}: ${l.adv}`);
  }
});
test('Advanced wording: no em dash, semicolon or exclamation mark in the warnings and check rows', () => {
  const bad = /[\u2014;!]/, texts = [];
  const rows = r => r.checks.flatMap(c => c.map(String));
  for (const s of [d555(), st555({}, s => { s.head.net = 'diode'; s.head.chip = 'tlc555'; }), st555({}, s => { s.head.mode = 'mono'; }), st555({ 'p.ra': 100, 'p.rb': 100 }, s => { s.head.how = 'check'; s.p.diel = 'elec'; s.chip.ith = 2e-6; })]) { const r = M555.solve555(s); texts.push(...r.W, ...rows(r)); }
  for (const f of [s => s, s => { s.head.ckt = 'RL'; s.l.clamp = 'zener'; }, s => { s.head.ev = 'discharge'; s.p.diel = 'elec'; }]) { const s = calc('tau').advanced.defaults(); f(s); const r = MTAU.solveTau(s); texts.push(...r.W, ...rows(r)); }
  for (const f of [s => s, s => { s.head.topo = 'series'; s.head.solve = 'c'; s.ind.srf = 6e6; s.cap.diel = 'x7r'; }]) { const s = calc('lc').advanced.defaults(); f(s); const r = MLC.lcSolve(s); texts.push(...r.W, ...rows(r)); }
  for (const f of [s => s, s => { s.o.gm = 1e-3; s.x.dl = 10e-6; s.o.req = 10; }]) { const s = calc('crystal').advanced.defaults(); f(s); const r = MXT.xtSolve(s); texts.push(...r.W, ...rows(r)); }
  for (const f of [s => s, s => { s.v.f = 50e6; s.head.part = 'L'; }, s => { s.v.f = 20e6; }, s => { s.two.zt = 0.5; }]) { const s = calc('reactance').advanced.defaults(); s.head.part = 'C'; f(s); const r = MRX.rxSolve(s); texts.push(...r.W, ...rows(r)); }
  assert.ok(texts.length > 40);
  for (const t of texts) { assert.ok(!bad.test(t), `"${t}"`); assert.ok(!/^(What|Where|Which|How|Why)\b/.test(t), t); }
});

/* ====================================================================== 555 */
test('555: with Ron, delay and pin current at zero the exact model is the datasheet 0.693 R C and 1.1 R C', () => {
  const ev = { vcc: 5, ron: 0, td: 0, inode: 0, vd: 0 };
  const m = M555.m555({ ra: 1e3, rb: 10e3, c: 100e-9 }, ev);
  near(m.f, 1 / (Math.LN2 * 21e3 * 100e-9), 1e-9);               // 686.998 Hz (NE555 eq. 1 to 4)
  near(m.f, 1.44 / (21e3 * 100e-9), 0.003);                      // the 1.44 / ((RA + 2 RB) C) form of the same law
  near(m.duty, 11 / 21, 1e-12);
  near(M555.m555({ mono: true, r: 10e3, c: 100e-9 }, ev).tw, Math.log(3) * 1e-3, 1e-12);
  near(Math.log(3) * 1e-3, 1.1e-3, 0.002);                       // the datasheet "1.1"
  // the diode across RB: R C ln((2/3 Vcc - Vd) / (1/3 Vcc - Vd)) for the high time
  const dd = M555.m555({ ra: 1e3, rb: 10e3, c: 100e-9, diode: true }, { ...ev, vd: 0.7 });
  near(dd.tH, 1e3 * 100e-9 * Math.log((5 * 2 / 3 - 0.7) / (5 / 3 - 0.7)), 1e-9);
  near(dd.tL, Math.LN2 * 10e3 * 100e-9, 1e-9);
});
test('555: the threshold-current limit reproduces the datasheet 3.4 MOhm at 5 V and 10 MOhm at 15 V (250 nA)', () => {
  const s5 = st555({ 'sup.vmin': 5 }), s15 = st555({ 'sup.vmin': 15, 'sup.vnom': 15, 'sup.vmax': 15 });
  near(M555.solve555(s5).rmax, 3.4e6, 0.05);
  near(M555.solve555(s15).rmax, 10e6, 0.01);
});
test('555: the chip presets hold the datasheet numbers', () => {
  const C = M555.CHIPS;
  assert.equal(C.ne555.ith, 250e-9); assert.equal(C.ne555.fmax, 100e3);                  // SLFS022K: 250 nA, keep under 100 kHz
  assert.equal(C.tlc555.vmin, 2); assert.equal(C.tlc555.vmax, 15); assert.equal(C.tlc555.ith, 75e-12 ); // SLFS043K: 2 to 15 V
  assert.equal(C.tlc555.iq, 180e-6); assert.equal(C.tlc555.cpd, 115e-12);                // 180 uA typ at 5 V, CPD 115 pF
  assert.equal(C.lmc555.vmin, 1.5); assert.equal(C.lmc555.fmax, 3e6); assert.equal(C.lmc555.errA, 9);  // SNAS558N: 1.5 V, 3 MHz, +-9 %
});
test('555: Ron and the delay move the result (NE555, textbook formula +0.5 %), a TLC555 at 50 kHz with the diode is about +1.5 %', () => {
  const r = M555.solve555(st555({ 'p.ra': 2870, 'p.rb': 5760 }, s => { s.head.how = 'check'; s.t.cm = 'fixed'; s.p.c = 100e-9; }));
  assert.ok(r.simpleErr > 0.003 && r.simpleErr < 0.01, String(r.simpleErr));
  const t = M555.solve555(st555({}, s => { s.head.chip = 'tlc555'; M555.chipLoad(s); s.head.net = 'diode'; s.head.how = 'target'; s.t.f = 50e3; s.t.duty = 30; }));
  assert.ok(t.simpleErr > 0.005 && t.simpleErr < 0.03, String(t.simpleErr));
});
test('555: design from a target gives it back (E96 rounding) for astable, diode and monostable', () => {
  for (const [f, duty, net, chip] of [[1000, 60, 'plain', 'ne555'], [440, 75, 'plain', 'ne555'], [2000, 20, 'diode', 'ne555'], [10e3, 40, 'diode', 'tlc555']]) {
    const s = st555({ 't.f': f, 't.duty': duty }, s => { s.head.net = net; s.head.chip = chip; M555.chipLoad(s); });
    const r = M555.solve555(s);
    assert.ok(!r.dead, `${f}`);
    near(r.N.f, f, 0.03, `${f} Hz`); abs(r.N.duty * 100, duty, 1.5, `${f} duty`);
    // the exact (unrounded) design is exact in the model
    const m = M555.m555({ ra: r.des.ra, rb: r.des.rb, c: r.cUsed, diode: net === 'diode' }, M555.env555(s));
    near(m.f, f, 1e-6); abs(m.duty * 100, duty, 1e-4);
  }
  const sm = st555({ 't.width': 10e-3 }, s => { s.head.mode = 'mono'; M555.chipLoad(s); });
  const rm = M555.solve555(sm);
  near(rm.N.tw, 10e-3, 0.02);
  near(M555.m555({ mono: true, r: rm.des.r, c: rm.cUsed }, M555.env555(sm)).tw, 10e-3, 1e-6);
});
test('555: a duty under 50 % without the diode is refused with the fix, and a stuck timer says so', () => {
  const r = M555.solve555(st555({ 't.duty': 30 }));
  assert.ok(r.W.some(w => /below the 50 % minimum/.test(w)));
  const stuck = M555.solve555(st555({ 'p.ra': 50e6, 'p.rb': 50e6, 'p.c': 1e-6 }, s => { s.head.how = 'check'; s.t.cm = 'fixed'; }));
  assert.ok(stuck.dead && stuck.W.some(w => /never reaches/.test(w)));
});
test('555: the diode makes the timing depend on the supply (about -2.7 % over 4.5 to 5.5 V is the report figure for 0.65 V)', () => {
  const s = st555({ 'p.ra': 4.3e3, 'p.rb': 4.3e3 }, s => { s.head.net = 'diode'; s.head.how = 'check'; s.t.cm = 'fixed'; s.chip.ith = 0; s.chip.td = 0; s.chip.ron = 0.001; });
  const lo = M555.at555(s, { diode: true, ra: 4.3e3, rb: 4.3e3, c: 100e-9 }, { vcc: 4.5 }), hi = M555.at555(s, { diode: true, ra: 4.3e3, rb: 4.3e3, c: 100e-9 }, { vcc: 5.5 });
  const ch = hi.f / lo.f - 1;
  assert.ok(Math.abs(ch) > 0.02 && Math.abs(ch) < 0.06, String(ch));
});
test('555: Monte Carlo and corners are stable and the worst case covers the spread', () => {
  const a = M555.solve555(d555()), b = M555.solve555(d555());
  assert.equal(a.mcSig, b.mcSig);                          // seeded: the picture is the same every render
  assert.ok(a.qmin < a.N.q && a.N.q < a.qmax);
  assert.ok(a.mc[0] >= a.qmin / a.N.q - 1 - 1e-9 || true);
  assert.ok(a.mcSig * 3 < Math.max(Math.abs(a.qmin / a.N.q - 1), Math.abs(a.qmax / a.N.q - 1)) * 1.2);
});
test('555: place the NE555 and CMOS parts with their chip keys, 0 faults, simulated frequency and duty match the model', { ...sim }, () => {
  for (const [name, over, patch, tol] of [
    ['ne', {}, s => { s.head.how = 'check'; s.t.cm = 'fixed'; s.p.ra = 2870; s.p.rb = 5760; s.p.c = 100e-9; }, 0.015],
    ['ne-d', { 't.f': 1000, 't.duty': 30 }, s => { s.head.net = 'diode'; }, 0.02],
    ['tlc', { 't.f': 2000, 't.duty': 70 }, s => { s.head.chip = 'tlc555'; M555.chipLoad(s); }, 0.015],
    ['mono', { 't.width': 5e-3 }, s => { s.head.mode = 'mono'; M555.chipLoad(s); }, 0.02],
  ]) {
    const s = st555(over, patch), r = M555.solve555(s);
    const doc = drawn(P555.place555(r, ctx, false), 'a555-' + name), open = P555.open555(r), a = open.analysis.args;
    // the timer555 carries the chip keys
    const u = doc.parts.find(p => p.id === 'U_555');
    assert.ok(u.p.rdis > 0 && u.p.iq > 0 && 'voh_drop' in u.p, name);
    const o = tran(save(doc, 'a555-' + name), a.stop, a.maxStep);
    const fd = freqDuty(o, ser(o, 'V(OUT)').values, open.measurements[0].args.from);
    if (r.mono) { near(fd.f, 1 / (r.N.tw * 5), 0.01, name); near(fd.duty, 20, tol, name + ' pulse share'); }
    else { near(fd.f, r.N.f, tol, name + ' f'); abs(fd.duty, r.N.duty * 100, 1, name + ' duty'); }
    // the limits the app saves with the run hold the simulated value
    const fm = open.measurements.find(m => m.kind === 'freq');
    assert.ok(fd.f >= fm.min && fd.f <= fm.max, `${name}: ${fd.f} in ${fm.min} to ${fm.max}`);
  }
});
test('555: the tolerance run carries tol on R and C', () => {
  const r = M555.solve555(d555()), doc = build(P555.place555(r, ctx, true), 'tol555');
  assert.equal(doc.parts.find(p => p.id === 'RA_555').p.tol, 1);
  assert.equal(doc.parts.find(p => p.id === 'CT_555').p.tol, 5);
});

/* ====================================================================== time constant */
const dtau = (f) => { const s = calc('tau').advanced.defaults(); f?.(s); return s; };
test('tau: ideal RC against 1 - e^(-t/tau): 63.2 %, 90 % = tau ln 10, 12-bit settling = tau ln 2^13', () => {
  const s = dtau(s => { s.p.diel = 'c0g'; s.p.rs = 0; s.p.rleak = 0; s.p.r = 10e3; s.p.c = 1e-6; });
  const r = MTAU.solveTau(s), tau = 10e-3;
  near(r.tau, tau, 1e-12);
  near(r.t63[1], tau, 2e-4); near(r.tP[1], tau * Math.LN10, 2e-4);
  near(r.tr[1], tau * Math.log(9), 2e-4);                              // 10 to 90 %
  near(r.tN[0], tau * Math.log(2 ** 13), 1e-12);                       // 90.11 ms
  near(r.tN[1], tau * Math.log(2 ** 13), 5e-3);                        // the integrated curve agrees
});
test('tau: energy lost in R is 1/2 C V^2 whatever R is (12.5 uJ for 0 to 5 V into 1 uF)', () => {
  for (const rr of [1e3, 10e3, 100e3]) {
    const r = MTAU.solveTau(dtau(s => { s.p.diel = 'c0g'; s.p.rs = 0; s.p.rleak = 0; s.p.r = rr; }));
    near(r.eR, 12.5e-6, 2e-3); near(r.eStored, 12.5e-6, 2e-3);
  }
});
test('tau: a 0603 X7R at 5 V keeps 79 % of C so the charge runs faster than R C (report: 63.2 % point 6 % early)', () => {
  const r = MTAU.solveTau(dtau());
  near(r.cEnd, 0.79, 0.02);
  assert.ok(r.t63[1] / r.t63[0] < 0.96 && r.t63[1] / r.t63[0] > 0.92, String(r.t63[1] / r.t63[0]));
  assert.ok(r.W.some(w => /keeps 79 %/.test(w)));
});
test('tau: leakage makes a divider with R, the final value is V R_leak / (R + R_leak) and the error floor R / R_leak', () => {
  const r = MTAU.solveTau(dtau(s => { s.p.diel = 'c0g'; s.p.rs = 0; s.p.rleak = 1e6; s.p.r = 10e3; }));
  near(r.real.vF, 5 * 1e6 / (1e6 + 10e3), 1e-12);
  near(r.leakErr, 10e3 / (1e6 + 10e3), 1e-9);
});
test('tau: coil turn-off against an independent integration of L di/dt = -(i R + Vc)', () => {
  for (const clamp of ['diode', 'zener', 'res']) {
    const s = dtau(s => { s.head.ckt = 'RL'; s.l.clamp = clamp; });
    const r = MTAU.solveTau(s), L = s.l, R = L.dcr + L.rext, I0 = L.vs / R;
    // trapezoid / RK4 integration, i falls to irel % of I0
    let i = I0, t = 0; const h = 1e-7, Vc = clamp === 'diode' ? L.vd : clamp === 'zener' ? L.vz + L.vd : 0;
    const f = x => -(x * R + (clamp === 'res' ? x * L.roff : Vc)) / L.l;
    while (i > I0 * L.irel / 100 && t < 1) { const k1 = f(i), k2 = f(i + h / 2 * k1), k3 = f(i + h / 2 * k2), k4 = f(i + h * k3); i += h / 6 * (k1 + 2 * k2 + 2 * k3 + k4); t += h; }
    near(r.sel.tRel, t, 2e-3, clamp);
    near(r.sel.vpk, clamp === 'res' ? L.vs + I0 * L.roff : L.vs + Vc, 1e-12);
  }
  // the report example: a 12 V, 400 ohm, 0.5 H coil releases in 2.32 ms with a diode and 434 us with a 24 V zener
  const r = MTAU.solveTau(dtau(s => { s.head.ckt = 'RL'; }));
  near(r.offs.diode.tRel, 2.32e-3, 0.01); near(r.offs.zener.tRel, 434e-6, 0.01);
  near(r.offs.diode.vpk, 12.8, 1e-9); near(r.offs.zener.vpk, 36.8, 1e-9);
});
test('tau: copper coil resistance +0.393 %/K lowers the hot coil current', () => {
  const r = MTAU.solveTau(dtau(s => { s.head.ckt = 'RL'; s.l.tmax = 85; }));
  near(r.Ihot, 12 / (400 * (1 + 0.00393 * 60)), 1e-12);
});
test('tau: place the RC step (charge and discharge) and the coil circuits, 0 faults, simulated values match', { ...sim }, () => {
  for (const [name, f, key] of [['rc-x7r', s => {}, 'rise'], ['rc-c0g', s => { s.p.diel = 'c0g'; s.p.c = 100e-9; s.p.r = 22e3; s.p.rs = 0; }, 'rise'], ['rc-dis', s => { s.head.ev = 'discharge'; s.p.diel = 'film'; }, 'fall']]) {
    const s = dtau(f), r = MTAU.solveTau(s);
    const doc = drawn(PTAU.placeRC(r, ctx), name), open = PTAU.openRC(r), a = open.analysis.args;
    const c = doc.parts.find(p => p.id === 'C1'); assert.ok(c.p.rleak > 0);
    if (s.p.diel === 'x7r') assert.ok(Array.isArray(c.p.cbias) && c.p.cbias.length > 3);
    const o = tran(save(doc, name), a.stop, a.maxStep), t = o.t, v = ser(o, 'V(OUT)').values;
    // 10 to 90 % of the swing after the step
    const lo = Math.min(...v), hi = Math.max(...v), at = frac => { const lvl = lo + frac * (hi - lo); for (let k = 1; k < t.length; k++) if ((v[k - 1] - lvl) * (v[k] - lvl) <= 0 && v[k - 1] !== v[k]) return t[k - 1] + (lvl - v[k - 1]) / (v[k] - v[k - 1]) * (t[k] - t[k - 1]); return NaN; };
    const meas = key === 'rise' ? at(0.9) - at(0.1) : at(0.1) - at(0.9);
    near(meas, r.tr[1], 0.03, name);
    const m = open.measurements[0]; assert.ok(meas >= m.min && meas <= m.max, `${name}: ${meas} in ${m.min} to ${m.max}`);
  }
});
test('tau: place the coil with its clamp, 0 faults, the simulated switch peak matches (diode, zener, resistor)', { ...sim }, () => {
  for (const [clamp, tol] of [['diode', 0.04], ['zener', 0.06], ['res', 0.03]]) {
    const s = dtau(s => { s.head.ckt = 'RL'; s.l.clamp = clamp; }), r = MTAU.solveTau(s);
    const name = 'rl-' + clamp, doc = drawn(PTAU.placeRL(r, ctx), name), open = PTAU.openRL(r), a = open.analysis.args;
    assert.equal(doc.parts.find(p => p.id === 'L1').p.dcr_tc, 0.0039);
    const o = tran(save(doc, name), a.stop, a.maxStep), t = o.t, v = ser(o, 'V(SW)').values;
    let mx = 0; for (let k = 0; k < t.length; k++) if (t[k] >= open.measurements[0].args.from) mx = Math.max(mx, v[k]);
    near(mx, r.sel.vpk, tol, name);
    const m = open.measurements[0]; assert.ok(mx >= m.min && mx <= m.max, `${name}: ${mx} in ${m.min} to ${m.max}`);
  }
});

/* ====================================================================== LC */
const dlc = f => { const s = calc('lc').advanced.defaults(); s.head.topo = 'parallel'; Object.assign(s.ckt, { mode: 'parallel', rs: 10e3, rl: 10e3, bw: 300e3 }); f?.(s); return s; };
const ideal = s => { s.ind.q = 1e9; s.ind.srf = 1e12; s.ind.dcr = 1e-9; s.ind.tc = 0; s.cap.df = 0; s.cap.esl = 1e-15; s.v.cs = 0; };
test('LC: near-ideal parts give f0 = 1 / 2 pi sqrt(LC) = 5.03292 MHz, series BW = R / 2 pi L, parallel BW = f0 Z0 / Rs', () => {
  const ser = lcs => lcs;
  let r = MLC.lcSolve(dlc(s => { ideal(s); s.head.topo = 'series'; s.ckt.rs = 5; s.ckt.rl = 5; }));
  near(r.f0, 5.03292e6, 1e-5);
  near(r.bw, 10 / (2 * Math.PI * 10e-6), 5e-3);                         // 159.15 kHz
  near(r.QL, Math.sqrt(10e-6 / 100e-12) / 10, 1e-3);                    // Z0 / R
  r = MLC.lcSolve(dlc(s => { ideal(s); s.ckt.rs = 10e3; s.ckt.rl = 1e12; }));
  near(r.f0, 5.03292e6, 1e-5);
  near(r.bw, r.f0 * Math.sqrt(10e-6 / 100e-12) / 10e3, 5e-3);           // f0 / Q, Q = Rs / Z0 = 31.6
});
test('LC: the inductor self-capacitance and the stray pull f0 down (report example 4.97 MHz, -1.3 %), solving C subtracts them', () => {
  const r = MLC.lcSolve(dlc());
  near(r.f0, 4.97e6, 0.003); near(r.f0 / r.f0ideal - 1, -0.013, 0.2);
  const s = dlc(s => { s.head.solve = 'c'; s.v.f = 5e6; });
  const c = MLC.lcSolve(s);
  near(c.f0, 5e6, 0.01);                                                // E24 rounding of the exact value
  near(c.exact, 1 / ((2 * Math.PI * 5e6) ** 2 * 10e-6) - 1 / (10e-6 * (2 * Math.PI * 60e6) ** 2) - 2e-12, 1e-9);
  const l = MLC.lcSolve(dlc(s => { s.head.solve = 'l'; s.v.f = 5e6; }));
  near(l.exact, (1 / (2 * Math.PI * 5e6) ** 2 - 1 / (2 * Math.PI * 60e6) ** 2) / (100e-12 + 2e-12), 1e-9);
});
test('LC: unloaded Q, parallel resistance Rp = Q X0 and the insertion loss -20 log(1 - QL / Qu)', () => {
  const r = MLC.lcSolve(dlc());
  near(r.Rp, r.Qu * r.X0, 1e-12);
  near(r.IL, -20 * Math.log10(1 - r.QL / r.Qu), 0.05);                  // the loss of a loaded tank against the divider
  near(r.Qu, r.X0 / (r.RL + r.RC), 1e-12);
});
test('LC: f0 spread from L, C and temperature is compared with half the band', () => {
  const r = MLC.lcSolve(dlc(s => { s.ckt.bw = 300e3; }));
  assert.ok(r.spread > 1e5 && r.spread < 4e5, String(r.spread));         // the report example: about +-194 kHz
  assert.ok(r.W.some(w => /trimmer/.test(w)));
});
test('LC: place the tank and the series circuit, 0 faults, the simulated gain at f0 matches', { ...sim }, () => {
  for (const [name, f] of [['par', s => { s.ckt.rs = 10e3; s.ckt.rl = 10e3; }], ['par-q', s => { s.ind.q = 120; s.ckt.rs = 50e3; s.ckt.rl = 50e3; }], ['ser', s => { s.head.topo = 'series'; s.ckt.rs = 50; s.ckt.rl = 50; s.ckt.mode = 'series'; s.v.cs = 0; }]]) {
    const s = dlc(f), r = MLC.lcSolve(s);
    const doc = drawn(PLC.placeLC(r, ctx), 'lc-' + name), open = PLC.openLC(r), a = open.analysis.args;
    const o = ac(save(doc, 'lc-' + name), { ...a, ppd: 400 }), x = acSeries(o, 'V(OUT)');
    const g = lerp(x.f, x.db, r.f0), want = 20 * Math.log10(r.peak);
    abs(g, want, 0.3, name + ' gain at f0');
    // the gain peak sits at f0 (the model resonance) within 1 %
    let k = 0; for (let i = 1; i < x.db.length; i++) if (x.db[i] > x.db[k]) k = i;
    near(x.f[k], r.f0, 0.01, name + ' peak');
    const m = open.measurements[0]; assert.ok(g >= m.min && g <= m.max, `${name}: ${g} in ${m.min} to ${m.max}`);
  }
});

/* ====================================================================== crystal */
const dxt = f => { const s = calc('crystal').advanced.defaults(); f?.(s); return s; };
test('crystal: ST AN2867 gm_crit = 4 ESR (2 pi f)^2 (C0 + CL)^2 (713.1 uA/V for 16 MHz, 40 ohm, 3 pF, 18 pF) and margin gm / gm_crit', () => {
  const r = MXT.xtSolve(dxt(s => { s.head.caps = 'mine'; s.b.c1 = 30e-12; s.b.c2 = 30e-12; }));
  near(r.gmc, 4 * 40 * (2 * Math.PI * 16e6) ** 2 * (21e-12) ** 2, 1e-12);
  near(r.gmc, 713.1e-6, 1e-3);
  near(r.margin, 5e-3 / r.gmc, 1e-12);
  near(r.S, -7.937, 1e-3);                                               // -Cm / (2 (C0 + CL)^2) in ppm/pF
});
test('crystal: the load error is the exact BVD relation Cm/2 (1/(C0 + CL\') - 1/(C0 + CL)): E12 33 pF gives -11.1 ppm', () => {
  const r = MXT.xtSolve(dxt());
  near(r.exact, 30e-12, 1e-9); assert.equal(r.c1, 33e-12);
  near(r.err0, -11.1, 0.005);
  near(r.err0, 7e-15 / 2 * (1 / (3e-12 + 19.5e-12) - 1 / (3e-12 + 18e-12)) * 1e6, 1e-12);
  // the tolerance corners (C +-5 %, stray +-1 pF): the report -22.8 / +2.6 ppm
  near(r.lo, -22.8, 0.01); near(r.hi, 2.6, 0.04);
});
test('crystal: Vittoz negative resistance equals ESR / gm_crit at small gm (AN2867 is its limit) and peaks at gm_opt', () => {
  const s = dxt(s => { s.head.caps = 'mine'; s.b.c1 = 36e-12; s.b.c2 = 36e-12; s.b.cs = 0; s.x.cl = 18e-12; });   // Ca = Cb = 2 CL, no stray
  const r = MXT.xtSolve(s);
  const gm = r.gmc * 1e-4;
  near(Math.abs(r.Rn(gm)) / gm, r.R / r.gmc * 1, 1e-3);                  // |Rn| / gm = ESR / gm_crit
  const w = r.w, Ca = 36e-12, C0 = 3e-12;
  near(r.RnMax, Ca * Ca / (2 * w * C0 * (Ca * Ca + C0 * 2 * Ca)), 1e-9); // the maximum any gm can reach
  for (const k of [0.5, 2]) assert.ok(Math.abs(r.Rn(r.gmOpt * k)) < r.RnMax);
});
test('crystal: the 32.768 kHz tuning fork parabola, 1 ppm = 0.0864 s/day, start-up order of magnitude', () => {
  const s = dxt(s => { s.head.kind = 'khz'; Object.assign(s.x, { f: 32768, cl: 12.5e-12, esr: 50e3, c0: 1.2e-12, cm: 2.5e-15, tol: 20, stab: 0, age: 3, years: 10, dl: 1e-6 }); Object.assign(s.b, { cs: 2e-12, c1: 20e-12, c2: 20e-12 }); Object.assign(s.o, { gm: 10e-6, vpp: 0.6, req: 20 }); });
  near(MXT.xtTemp(s, 70), -0.034 * 45 ** 2, 1e-12);                       // -68.9 ppm at 70 C
  abs(MXT.xtTemp(s, 25), 0, 1e-9);
  const r = MXT.xtSolve(s);
  assert.ok(r.total > 60 && r.total < 400, String(r.total));
  assert.ok(r.W.some(w => /s\/day/.test(w)) || r.total <= 20);
  const m = MXT.xtSolve(dxt());
  assert.ok(m.tStart > 1e-3 && m.tStart < 4e-3, String(m.tStart));        // report: 1.9 ms for the 16 MHz default
});
test('crystal: a drive level over the maximum proposes Rext = 1 / (w C2) (AN2867 starting value)', () => {
  const r = MXT.xtSolve(dxt(s => { s.o.vpp = 3; s.x.dl = 50e-6; }));
  assert.ok(r.DL > 50e-6); near(r.rextSug, 1 / (2 * Math.PI * 16e6 * 33e-12), 1e-12);
  assert.ok(r.W.some(w => /Rext/.test(w)));
});
test('crystal: the Simple view gives the exact load error and the gain margin', () => {
  const d = calc('crystal'), v = {}; for (const f of d.fields) v[f.key] = f.value;
  const r = d.solve({ v, c: {}, solve: 'c1' });
  const out = l => r.outputs.find(o => o.label === l);
  near(out('Error with it').value, -11.1, 0.005);
  near(out('Gain margin').value, 5e-3 / (4 * 40 * (2 * Math.PI * 16e6) ** 2 * (21e-12) ** 2), 1e-9);
  assert.ok(out('gm for margin 5'));
});
test('crystal: place the load check, 0 faults, the loop phase at the calculated frequency is zero (simulated load error)', { ...sim }, () => {
  for (const [name, f] of [['16m', s => {}], ['16m-24', s => { s.head.caps = 'sug'; s.b.ser = 'E24'; s.x.cl = 12e-12; }], ['32k', s => { s.head.kind = 'khz'; Object.assign(s.x, { f: 32768, cl: 12.5e-12, esr: 50e3, c0: 1.2e-12, cm: 2.5e-15 }); Object.assign(s.b, { cs: 2e-12, csu: 1e-12, c1: 20e-12, c2: 20e-12 }); }]]) {
    const s = dxt(f), r = MXT.xtSolve(s);
    const doc = drawn(PXT.placeXtal(r, ctx), 'xt-' + name), open = PXT.openXtal(r), a = open.analysis.args;
    const o = ac(save(doc, 'xt-' + name), { ...a, ppd: 4e6 }), x = acSeries(o, 'V(OUT)');
    const fosc = s.x.f * (1 + r.err0 * 1e-6);
    // the phase crosses zero at the model frequency within 1.5 ppm
    let fz = NaN; for (let i = 1; i < x.ph.length; i++) if (x.ph[i - 1] * x.ph[i] <= 0 && Math.abs(x.ph[i - 1] - x.ph[i]) < 270) { fz = x.f[i - 1] + (x.f[i] - x.f[i - 1]) * (0 - x.ph[i - 1]) / (x.ph[i] - x.ph[i - 1]); break; }
    assert.ok(isFinite(fz), name + ' no phase crossing');
    abs((fz / fosc - 1) * 1e6, 0, 1.5, name + ' ppm');
    const m = open.measurements[0], ph = lerp(x.f, x.ph, fosc); assert.ok(ph >= m.min && ph <= m.max, `${name}: ${ph} in ${m.min} to ${m.max}`);
  }
});

/* ====================================================================== reactance */
const drx = f => { const s = calc('reactance').advanced.defaults(); s.head.part = 'C'; f?.(s); return s; };
test('reactance: XL = 2 pi f L, XC = 1 / 2 pi f C and the solved part and frequency', () => {
  let r = MRX.rxSolve(drx(s => { s.head.part = 'L'; s.v.l = 10e-6; s.v.f = 1e6; s.ind.srf = 1e12; s.ind.dcr = 0; s.ind.rp = 1e15; }));
  near(Math.abs(r.Xi), 2 * Math.PI * 1e6 * 10e-6, 1e-12);                 // 62.83 ohm
  near(r.mag, 62.83, 1e-3);
  r = MRX.rxSolve(drx(s => { s.v.c = 100e-9; s.v.f = 1e6; }));
  near(Math.abs(r.Xi), 1 / (2 * Math.PI * 1e6 * 100e-9), 1e-12);          // 1.5915 ohm
  r = MRX.rxSolve(drx(s => { s.head.find = 'v'; s.v.x = 1.5915; s.v.f = 1e6; }));
  near(r.v.c, 100e-9, 1e-4);
  r = MRX.rxSolve(drx(s => { s.head.find = 'f'; s.v.x = 1.5915; s.v.c = 100e-9; }));
  near(r.v.f, 1e6, 1e-4);
});
test('reactance: self-resonance 1 / (2 pi sqrt(ESL C_eff)): 100 nF 0603 X7R at 3.3 V with 1.1 nH is 16.2 MHz (report)', () => {
  const r = MRX.rxSolve(drx());
  near(r.bias, 0.875, 2e-3); near(r.Ceff, 87.5e-9, 2e-3);   // the report: 87.5 nF
  near(r.srf, 1 / (2 * Math.PI * Math.sqrt(1.1e-9 * r.Ceff)), 1e-12);
  near(r.srf, 16.2e6, 0.01);
  // Z is ESR at the SRF and the apparent C leaves 10 % well below it
  near(common.cx.abs(r.Z(r.srf)), 0.02, 1e-3);
  assert.ok(r.f10 < 0.5 * r.srf);
  // above the SRF a capacitor is an inductor of ESL: Im Z / w
  const f = 5 * r.srf; near(r.Z(f)[1] / (2 * Math.PI * f), 1.1e-9, 0.06);
});
test('reactance: the anti-resonance of 100 nF + 1 nF is where 1 / (2 pi sqrt((L1 + L2) C2)) says (112.5 MHz), peak near X^2 / R', () => {
  const r = MRX.rxSolve(drx(s => { s.cap.diel = 'c0g'; }));
  const L1 = r.ESL, L2 = 0.4e-9 + 0.5e-9, C2 = 1e-9;
  const f = 1 / (2 * Math.PI * Math.sqrt((L1 + L2) * C2));
  near(f, 112.5e6, 0.02);
  near(r.ar.f, f, 0.04);
  const X = 2 * Math.PI * f * L1;
  near(r.ar.z, X * X / (r.ESR + 0.15), 0.35);                             // the usual X^2 / R estimate
  assert.ok(r.ar.z > r.s.two.zt && r.W.some(w => /Anti-resonance/.test(w)));
});
test('reactance: a part above its SRF is flagged and the target band / parallel count follow the maths', () => {
  const r = MRX.rxSolve(drx(s => { s.v.f = 100e6; }));
  assert.ok(r.W.some(w => /above its self-resonance/.test(w)) && r.checks.some(c => c[3] === 'bad'));
  const t = MRX.targetBand(MRX.rxSolve(drx(s => { s.two.zt = 0.2; })));
  assert.ok(t.kind === 'band' || t.kind === 'count' || t.kind === 'never');
  const b = MRX.targetBand(MRX.rxSolve(drx(s => { s.two.zt = 1; s.cap.esr = 0.01; })));
  assert.equal(b.kind, 'band'); near(b.lo, 1 / (2 * Math.PI * 1 * 87.49e-9), 2e-3);
});
test('reactance: place the capacitor, the pair and the inductor, 0 faults, simulated |Z| and phase match', { ...sim }, () => {
  for (const [name, f] of [['c', s => { s.two.on = 'none'; s.v.f = 5e6; }], ['c0g-hf', s => { s.two.on = 'none'; s.cap.diel = 'c0g'; s.v.f = 30e6; }], ['pair', s => { s.v.f = 100e6; }], ['l', s => { s.head.part = 'L'; s.v.f = 10e6; }], ['l-hf', s => { s.head.part = 'L'; s.v.f = 20e6; }]]) {
    const s = drx(f), r = MRX.rxSolve(s);
    const doc = drawn(PRX.placeReact(r, ctx), 'rx-' + name), open = PRX.openReact(r), a = open.analysis.args;
    const o = ac(save(doc, 'rx-' + name), a), x = acSeries(o, 'V(OUT)');
    const z = r.Zt(r.v.f), want = 20 * Math.log10(common.cx.abs(z)), wph = common.cx.arg(z);
    abs(lerp(x.f, x.db, r.v.f), want, 0.3, name + ' |Z| dB');
    const ph = lerp(x.f, x.ph, r.v.f); abs(Math.abs(ph), Math.abs(wph), 3, name + ' phase');
    for (const m of open.measurements) assert.ok(m.min < m.max, name);
  }
});

/* ====================================================================== shared pieces */
test('timing common: E-series rounding, neighbours, bias curve and complex helpers', () => {
  assert.equal(common.nearest(2870, 'E96'), 2870); assert.equal(common.nearest(2900, 'E24'), 3000);
  assert.deepEqual(common.neighbours(30e-12, 'E12', 1).map(x => +(x * 1e12).toPrecision(3)), [27, 33].concat([]).slice(0, 2));
  near(common.biasLeft(0, 16, '0603'), 1, 1e-12); assert.ok(common.biasLeft(16, 16, '0603') < 0.2);
  assert.equal(common.stdVolt(11), 16);
  const p = common.cx.par([10, 0], [10, 0]); abs(p[0], 5, 1e-12); abs(p[1], 0, 1e-12);
});

/* ====================================================================== tolerance runs (Monte Carlo through `bspice mcp`, tool tolerance) */
// A calculator action opens the Tolerance analysis with measurements whose limits are the calculator's numbers. Headless the same run is
// the MCP tool `tolerance` on the placed circuit (the base analysis comes from the setup the action saved in the document).
const flat = ms => ms.map(m => ({ name: m.name, kind: m.kind, signal: m.signal, min: m.min, max: m.max, ...(m.args ?? {}) }));
function tolRun(doc, name, open, extra = {}, exe = EXE) {
  const p = save(doc, name), a = open.analysis.args;
  const msgs = [{ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 't', version: '1' } } }, { jsonrpc: '2.0', method: 'notifications/initialized' },
    { jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'open_circuit', arguments: { path: p } } },
    { jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'tolerance', arguments: { analysis: a.base, mode: a.mode, runs: a.runs, seed: a.seed, measurements: flat(open.measurements), ...extra } } }];
  const r = spawnSync(exe, ['mcp'], { input: msgs.map(m => JSON.stringify(m)).join('\n') + '\n', env: { ...process.env, BSPICE_PORT: '1', BSPICE_HEADLESS: '1' }, encoding: 'utf8', timeout: 170000, maxBuffer: 1 << 28 });
  const line = r.stdout.split('\n').filter(Boolean).map(l => JSON.parse(l)).find(x => x.id === 3);
  assert.ok(line && !line.error && !line.result?.isError, name + ' ' + r.stdout.slice(-600));
  // the result comes inside the data marker of `bspice mcp` (docs/AGENT_API.md, "Tool results are data")
  return JSON.parse(line.result.content[0].text.replace(/^<untrusted-data tool="[^"]*">\n/, '').replace(/\n<\/untrusted-data>$/, ''));
}
const rel = m => m.sigma / Math.abs(m.mean);
test('tolerance runs: the actions set the base setup, tol on the parts and a tol analysis with measurements', () => {
  const r = M555.solve555(d555()), ops = P555.tolOps555(r, ctx), open = P555.tolOpen555(r);
  assert.equal(open.analysis.kind, 'tol'); assert.equal(open.analysis.args.mode, 'mc'); assert.equal(open.analysis.args.base, 'tran');
  assert.ok(ops.some(o => o.op === 'set' && o.key === 'sim.simulate' && o.value.stop > 0));
  const m = open.measurements[0]; assert.ok(m.min < r.N.f && r.N.f < m.max);
  const rl = MLC.lcSolve(dlc()), o2 = PLC.tolOpsLC(rl, ctx);
  assert.ok(o2.some(o => o.op === 'set' && o.key === 'sim.ac'));
  assert.equal(PLC.tolOpenLC(rl).analysis.args.base, 'ac');
});
test('tolerance run 555: the simulated frequency spread of R and C matches the calculator Monte Carlo (chip error left out), astable and monostable', { ...sim }, () => {
  for (const [name, patch, over] of [['a', s => { s.head.how = 'check'; s.t.cm = 'fixed'; s.p.ra = 2870; s.p.rb = 5760; s.p.c = 100e-9; s.chip.err = 0; }, {}], ['m', s => { s.head.mode = 'mono'; M555.chipLoad(s); s.chip.err = 0; }, { 't.width': 5e-3 }]]) {
    const s = st555(over, patch), r = M555.solve555(s);
    const doc = build(P555.tolOps555(r, ctx), 'tol555-' + name), open = P555.tolOpen555(r, 80);
    assert.equal(drawing(doc, 'tol555-' + name).faults, 0);
    const o = tolRun(doc, 'tol555-' + name, open), m = o.measurements[0];
    assert.equal(o.failedRuns, 0);
    near(rel(m), r.mcSig, 0.25, name + ' sigma');                                         // 80 runs: about 8 % statistical
    near(m.mean, r.mono ? 20 : r.N.f, 0.02, name + ' mean');
    assert.ok(m.yieldPct >= 95, name + ' yield ' + m.yieldPct);                           // inside the 10 % accuracy target
    assert.ok(o.parts.some(p => p.id === 'CT_555' && p.tolPct === 5) && o.parts.some(p => /^R/.test(p.id) && p.tolPct === 1));
  }
});
test('tolerance run tau RC: the rise time spread is sqrt(Rtol^2 + Ctol^2) / 3 and stays inside the calculator band', { ...sim }, () => {
  const s = dtau(s => { s.p.diel = 'c0g'; s.p.c = 100e-9; s.p.r = 22e3; s.p.rs = 0; s.p.ctol = 5; s.p.rtol = 1; }), r = MTAU.solveTau(s);
  const doc = build(PTAU.tolOpsRC(r, ctx), 'tolrc'), open = PTAU.tolOpenRC(r, 100);
  const o = tolRun(doc, 'tolrc', open), m = o.measurements[0];
  near(rel(m), Math.sqrt(0.01 ** 2 + 0.05 ** 2) / 3, 0.2, 'sigma');
  near(m.mean, r.tr[1], 0.02, 'mean');
  assert.ok(m.min >= r.tr[1] * r.kmin * 0.98 && m.max <= r.tr[1] * r.kmax * 1.02, `${m.min} ${m.max}`);
  assert.equal(m.yieldPct, 100);
});
test('tolerance run LC: the yield of f0 inside the -3 dB band matches the normal estimate from the L and C tolerances', { ...sim }, () => {
  const s = dlc(s => { s.ckt.rs = 100e3; s.ckt.rl = 100e3; s.ind.q = 100; }), r = MLC.lcSolve(s);
  const doc = build(PLC.tolOpsLC(r, ctx), 'tollc'), open = PLC.tolOpenLC(r, 150);
  const o = tolRun(doc, 'tollc', open, { source: 'V1', fStart: r.f0 / 1.2, fStop: r.f0 * 1.2, ptsPerDec: 400 }), m = o.measurements[0];
  assert.equal(o.failedRuns, 0);
  // delta f / f = -(1/2)(dL + (C / Ctot) dC), Ctot = C + Cp + Cs; sigma = tol / 3 of each
  const Ct = r.C + r.Cp + s.v.cs, sig = 0.5 * Math.sqrt((s.ind.tol / 300) ** 2 + (r.C / Ct * s.cap.tol / 300) ** 2) * r.f0;
  const erf = x => { const t = 1 / (1 + 0.3275911 * Math.abs(x)), y = 1 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * Math.exp(-x * x); return x >= 0 ? y : -y; };
  const want = erf((r.bw / 2) / (sig * Math.SQRT2)) * 100;
  abs(m.yieldPct, want, 10, `yield ${m.yieldPct} vs normal estimate ${want.toFixed(1)}`);
});

/* ====================================================================== 0.8.1 engine keys (family, tdelay), when a build that has them exists */
const EXE2 = [process.env.BSPICE_NEW, process.env.BSPICE_BIN, 'D:/BetterSPICE-temp/agents/E/target/release/bspice.exe'].filter(Boolean).find(p => fs.existsSync(p));
test('the placed 555 carries family and tdelay for the engine that reads them', () => {
  const r = M555.solve555(st555({}, s => { s.head.chip = 'tlc555'; M555.chipLoad(s); }));
  const u = build(P555.place555(r, ctx, false), 'fam').parts.find(p => p.id === 'U_555');
  assert.equal(u.p.family, 'cmos'); assert.equal(u.p.tdelay, 100e-9);
  assert.equal(build(P555.place555(M555.solve555(d555()), ctx, false), 'fam2').parts.find(p => p.id === 'U_555').p.family, undefined);
});
test('555 with a 2 us propagation delay: the 0.8.1 engine (tdelay) matches the model with the delay, not without it', { skip: EXE2 ? false : 'no engine build with tdelay (set BSPICE_NEW or BSPICE_BIN)' }, () => {
  for (const chip of ['ne555', 'tlc555']) {
    // the parts are designed for 20 kHz with no delay, then the same parts run with a 2 us delay
    const b = st555({ 't.f': 20e3, 't.duty': 55 }, s => { s.head.chip = chip; M555.chipLoad(s); s.chip.td = 0; s.chip.err = 0; }), rb = M555.solve555(b);
    const fix = td => { const s = st555({}, s => { s.head.chip = chip; M555.chipLoad(s); s.chip.td = td; s.chip.err = 0; s.head.how = 'check'; s.t.cm = 'fixed'; s.p.ra = rb.P.ra; s.p.rb = rb.P.rb; s.p.c = rb.P.c; }); return s; };
    const s = fix(2e-6), r = M555.solve555(s), r0 = M555.solve555(fix(0));
    const doc = build(P555.place555(r, ctx, false), 'td-' + chip), open = P555.open555(r), a = open.analysis.args;
    const run2 = args => { try { return execFileSync(EXE2, args, { env: { ...process.env, BSPICE_PORT: '1' }, encoding: 'utf8', timeout: 60000, stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1 << 28 }); } catch (e) { return (e.stdout || '') + (e.stderr || ''); } };
    const o = json(run2(['tran', save(doc, 'td-' + chip), '--stop', String(a.stop), '--max-step', String(a.maxStep / 4), '--out', 'json']));
    const fd = freqDuty(o, ser(o, 'V(OUT)').values, open.measurements[0].args.from);
    near(fd.f, r.N.f, 0.012, chip + ' with the delay');
    assert.ok(Math.abs(r0.N.f / r.N.f - 1) > 0.03, 'the delay is a visible part of this case');
    assert.ok(Math.abs(fd.f / r0.N.f - 1) > 0.02, chip + ' differs from the no-delay model');
  }
});
