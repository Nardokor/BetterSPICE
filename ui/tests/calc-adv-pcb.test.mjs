// PCB Advanced views (trace, via, impedance, wire): the model functions against the outside references the research report
// cites (IPC-2221, IPC-2152 fits, IPC-6012, NEC 310.17, IEC 60949, Onderdonk, the engine's own `bspice tline-calc`), and every
// placed circuit run headless through bspice and compared with the calculator.
// Run: node --test ui/tests/calc-adv-pcb.test.mjs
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
const TM = await vite.ssrLoadModule('/src/calc/adv/trace/model.ts');
const TP = await vite.ssrLoadModule('/src/calc/adv/trace/place.ts');
const VM = await vite.ssrLoadModule('/src/calc/adv/via/model.ts');
const VP = await vite.ssrLoadModule('/src/calc/adv/via/place.ts');
const ZM = await vite.ssrLoadModule('/src/calc/adv/impedance/model.ts');
const ZP = await vite.ssrLoadModule('/src/calc/adv/impedance/place.ts');
const WM = await vite.ssrLoadModule('/src/calc/adv/wire/model.ts');
const WP = await vite.ssrLoadModule('/src/calc/adv/wire/place.ts');
const PH = await vite.ssrLoadModule('/src/calc/adv/pcbphys.ts');
const { applyOp, emptyDoc } = await vite.ssrLoadModule('/src/editor/docops.ts');
const byId = id => CALCS.find(c => c.id === id);

const near = (a, b, rel, what) => assert.ok(Math.abs(a / b - 1) <= rel, `${what}: ${a} vs ${b} (${((a / b - 1) * 100).toFixed(4)} %, allowed ${rel * 100} %)`);
const close = (a, b, abs, what) => assert.ok(Math.abs(a - b) <= abs, `${what}: ${a} vs ${b} (diff ${(a - b).toPrecision(4)}, allowed ${abs})`);

/* ---------- the simulator ---------- */
const exeCandidates = [process.env.BSPICE, 'D:/BetterSPICETest/bspice.exe', path.join(here, '..', '..', 'target', 'release', 'bspice.exe')].filter(Boolean);
const env = { ...process.env, BSPICE_PORT: '1' };
const EXE = exeCandidates.find(p => { try { return fs.existsSync(p) && /check-drawing/.test(execFileSync(p, ['app', 'help'], { env, encoding: 'utf8', timeout: 20000, stdio: ['ignore', 'pipe', 'pipe'] })); } catch { return false; } });
const work = fs.mkdtempSync(path.join(process.env.CALC_TEST_TMP || (fs.existsSync('D:/BetterSPICE-temp') ? 'D:/BetterSPICE-temp' : os.tmpdir()), 'calc-adv-pcb-'));
after(() => fs.rmSync(work, { recursive: true, force: true }));
const run = args => { try { return execFileSync(EXE, args, { env, encoding: 'utf8', timeout: 30000, stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1 << 28 }); } catch (e) { return (e.stdout || '') + (e.stderr || ''); } };
const json = txt => { const i = txt.indexOf('{'); if (i < 0) throw new Error('no JSON: ' + txt.slice(0, 400)); return JSON.parse(txt.slice(i)); };
const sim = { skip: EXE ? false : 'no bspice with check-drawing (set BSPICE)' };
const save = (doc, name) => { const p = path.join(work, name + '.bsc'); fs.writeFileSync(p, JSON.stringify(doc)); return p; };
const build = (ops, name, base) => { let doc = base ?? emptyDoc(name); for (const o of ops) doc = applyOp(doc, o).doc; return doc; };
function noFaults(doc, name) { const p = save(doc, name + '.check'); const c = JSON.parse(run(['app', '--file', p, 'check-drawing'])); assert.equal(c.faults, 0, name + ' ' + JSON.stringify(c.lines ?? c.findings)); }
const opv = file => { const j = json(run(['op', file])); return Object.fromEntries(j.net_names.map((n, i) => [n, j.node_v[i]])); };
function tran(file, stop, step) {
  const o = path.join(work, path.basename(file, '.bsc') + '.csv');
  run(['tran', file, '--stop', String(stop), '--max-step', String(step), '--out', o]);
  const lines = fs.readFileSync(o, 'utf8').trim().split(/\r?\n/), split = l => l.match(/"[^"]*"|[^,]+/g).map(x => x.replace(/"/g, '')), head = split(lines[0]);
  const rows = lines.slice(1).map(l => split(l).map(Number));
  return { head, t: rows.map(r => r[0]), col: n => { const i = head.findIndex(h => h.toLowerCase().includes(n.toLowerCase())); assert.ok(i >= 0, `${n} in ${head}`); return rows.map(r => r[i]); } };
}
function acAt(file, source, f, signal, span = 10) {
  const o = json(run(['ac', file, '--source', source, '--fstart', String(f / span), '--fstop', String(f * span), '--ppd', '200', '--out', 'json']));
  const s = o.series.find(x => x.name.toLowerCase() === signal.toLowerCase()); assert.ok(s, `${signal} in ${o.series.map(x => x.name)}`);
  const F = o.f, m = s.mag_db; let k = F.findIndex(x => x >= f); if (k <= 0) k = 1; const u = Math.log(f / F[k - 1]) / Math.log(F[k] / F[k - 1]);
  return m[k - 1] + u * (m[k] - m[k - 1]);
}
const tlcalc = (variant, kv, diff = false) => json(run(['tline-calc', variant, ...(diff ? ['--diff'] : []), ...Object.entries(kv).map(([k, v]) => `${k}=${v}`)]));

/** 12 V source, a long wire (selected), a load */
function baseDoc(rload, wire = [4, 4, 20, 4]) {
  return build([
    { op: 'add', part: { type: 'vdc', id: 'V1', pins: [[4, 4], [4, 8]], p: { v: 12 } } },
    { op: 'add', part: { type: 'res', id: 'RL', pins: [[20, 4], [20, 8]], p: { r: rload } } },
    { op: 'add', part: { type: 'gnd', id: 'GND1', pins: [[12, 10]] } },
    { op: 'wire', a: [4, 8], b: [4, 10] }, { op: 'wire', a: [4, 10], b: [12, 10] }, { op: 'wire', a: [12, 10], b: [20, 10] }, { op: 'wire', a: [20, 8], b: [20, 10] },
    { op: 'wire', a: [wire[0], wire[1]], b: [wire[2], wire[3]] },
    { op: 'label', name: 'SRC', at: [4, 4] }, { op: 'label', name: 'LOAD', at: [20, 4] },
  ], 'base');
}
const ctxFor = (wire = [4, 4, 20, 4]) => ({ selection: [{ id: `w:${wire.join(',')}`, type: 'wire', p: {} }], placeAt: [30, 4], measured: {} });

/* ================================================================ registration */
test('trace, via, impedance and wire have an Advanced view and link their shared values', () => {
  for (const id of ['trace', 'via', 'impedance', 'wire']) {
    const d = byId(id); assert.ok(d.advanced, id);
    const a = d.advanced.defaults(); assert.equal(typeof a, 'object');
    for (const l of d.advanced.links ?? []) { assert.ok(d.fields.some(f => f.key === l.simple), `${id} simple ${l.simple}`); assert.ok(l.adv in a, `${id} adv ${l.adv}`); }
    for (const l of d.advanced.choiceLinks ?? []) { assert.ok((d.choices ?? []).some(c => c.key === l.simple), `${id} choice ${l.simple}`); assert.ok(l.adv in a, `${id} adv choice ${l.adv}`); }
  }
});

/* ================================================================ trace */
const trS = over => ({ ...TM.trDefaults(), ...over });
test('trace: IPC-2221 width of 1 A and 3 A at +10 C, 1 oz outer: 11.83 and 53.82 mil (the chart formula by hand)', () => {
  for (const [I, mil] of [[1, 11.83], [3, 53.82]]) {
    const r = TM.trSolve(trS({ I, dT: 10, etch: 0, plating: 0, thk: 'nom', Iac: 0, n: 1, Ta: 25 }));
    near(r.need['2221'] / PH.MIL, mil * 1e-3 / 1e-3 * 1, 0.005, `${I} A`);
  }
});
test('trace: IPC-2152 modifiers: a plane 0.2 mm under the trace is area x0.43 and rise x0.38, a 0.8 mm board needs x1.84 area (chart fits, NinjaCalc)', () => {
  const M = TM.trMods(trS({ plane: 'yes', pd: 0.2e-3, tb: 1.6e-3 }));
  near(M.mp, 0.43, 0.01, 'plane area'); near(Math.pow(M.mp, 1.15), 0.38, 0.02, 'plane rise');
  near(TM.trMods(trS({ plane: 'no', tb: 0.8e-3 })).mb, 1.84, 0.01, '0.8 mm board');
  // the three published chart ends: 0.72 and 2.36 mm board, 0.14 and 2.4 mm plane
  assert.equal(TM.trMods(trS({ tb: 0.5e-3 })).out.length, 1);
  assert.equal(TM.trMods(trS({ pd: 5e-3, plane: 'yes' })).out.length, 1);
  assert.equal(TM.trMods(trS({ pd: 5e-3, plane: 'no' })).out.length, 0);
  // the rise at a fixed width: bare board at the Brooks and Adam fit, with modifiers it scales by m^1.15
  const T = trS({ plane: 'yes' }), M2 = TM.trMods(T);
  const bare = TM.trRise(T, M2, '2152', 5, 2e-3, 35e-6), mod = TM.trRise(T, M2, '2152m', 5, 2e-3, 35e-6);
  near(bare, 215.3 * 25 * Math.pow(2e-3 / PH.MIL, -1.15) / (35e-6 / PH.MIL), 1e-9, 'BA-15 fit');
  near(mod / bare, Math.pow(M2.m, 1.15), 1e-9, 'modifier');
});
test('trace: IPC-6012 minimum copper after processing: the thin-copper corner raises the rise by the inverse of the copper (c = -1 outside)', () => {
  const r = TM.trSolve(trS({ I: 8, dT: 20, Ta: 50, w: 2.5e-3, mode: 'check', etch: 0 }));
  near(r.th.nom, 60e-6, 1e-9, 'nominal 1 oz + 25 um'); near(r.th.min, 47.9e-6, 1e-9, 'IPC-6012 minimum');
  near(r.cs[1].rise / r.cs[0].rise, 60 / 47.9, 0.002, 'thin copper corner');
  assert.equal(r.W, r.cs[3], 'the worst corner sets the width');
  // the width is sized on the worst corner: at the sized width the worst corner holds the allowed rise
  const s = TM.trSolve(trS({ I: 8, dT: 20, mode: 'size', n: 1, Iac: 0 }));
  assert.ok(s.W.rise <= 20.0001 && s.W.rise > 19, `worst-corner rise ${s.W.rise}`);
  assert.equal(Math.round(s.T.w * 2e4) / 2e4, s.T.w, 'rounded to 0.05 mm');
});
test('trace: the pulse model agrees with the adiabatic closed form with R(T) at 20 ms, and Onderdonk melting is the IEC 60949 equation with 1083 C', () => {
  const r = TM.trSolve(trS({ mode: 'check', w: 2.1e-3, etch: 0, Ip: 100, tp: 20e-3, Ta: 50, Iac: 0 }));
  const W = r.W, k = 100 * 100 * 1.724e-8 * 0.00393 / (3.45e6 * (W.w * W.t) ** 2), T = (W.Tt - 20 + 1 / 0.00393) * Math.exp(k * 20e-3) + 20 - 1 / 0.00393;
  near(r.pulseT(100, 20e-3) - 20, T - 20, 0.04, 'pulse temperature');
  near(PH.kAdi(70, 160), 115, 0.004, 'k PVC'); near(PH.kAdi(90, 250), 143, 0.004, 'k XLPE'); near(PH.kAdi(25, 1083), 288, 0.004, 'Onderdonk in mm2');
  // 30 AWG, 1 s: Onderdonk 14.7 A
  const A = Math.PI / 4 * (0.127e-3 * Math.pow(92, 6 / 39)) ** 2 * 1e6;
  near(PH.kAdi(25, 1083) * A, 14.7, 0.01, 'Onderdonk 30 AWG 1 s');
});
test('trace: skin form of the engine, R(f) / Rdc over a plane and the corner table resistance at the trace temperature', () => {
  const r = TM.trSolve(trS({ mode: 'check', w: 2.5e-3, fac: 400e3, Iac: 1 }));
  const rs = Math.sqrt(Math.PI * 400e3 * PH.MU0 * PH.RHO), rdc = PH.RHO / (r.W.w * r.W.t);
  near(r.W.rac, Math.sqrt(1 + (rs / r.W.w / rdc) ** 2), 1e-9, 'over a plane');
  near(r.W.R, PH.rhoT(r.W.Tt) * 0.06 / (r.W.w * r.W.t), 1e-9, 'R at the trace temperature');
  assert.ok(TM.racRatio(r.W.w, r.W.t, 400e3, false) < TM.racRatio(r.W.w, r.W.t, 400e3, true), 'no plane: the current spreads over the whole perimeter');
});
test('trace Simple view: the plane distance and the board thickness now follow the IPC-2152 modifier fits (a plane 0.2 mm away: width x0.38^(1/1.15))', () => {
  const d = byId('trace'), s = c => ({ v: { ...Object.fromEntries(d.fields.map(f => [f.key, f.value])), I: 5, dT: 20 }, c: { ...Object.fromEntries(d.choices.map(x => [x.key, x.value])), method: 'ipc2152', ...c }, solve: 'w' });
  const free = d.solve(s({})).extra.wMil, pl = d.solve(s({ plane: 'adj' })).extra.wMil;
  const M = TM.trMods(trS({ plane: 'yes', pd: 0.2e-3, tb: 1.6e-3 })), M0 = TM.trMods(trS({ plane: 'no', tb: 1.6e-3 }));
  near(pl / free, Math.pow(M.m / M0.m, 1.15 / 1.15), 0.001, 'ratio of the areas');
});

test('trace action: R_TRACE at the trace temperature in series with the wire: drawing clean, the simulated drop equals I x R of the calculator', sim, () => {
  const r = TM.trSolve(trS({ I: 3, dT: 10, L: 0.1, Ta: 25 })), ctx = ctxFor();
  assert.ok(TP.traceSeriesOps(r, ctx));
  assert.equal(TP.traceSeriesOps(r, ctxFor([4, 4, 7, 4])), null, 'a wire shorter than the part is not offered');
  const doc = build(TP.traceSeriesOps(r, ctx), 'tr-series', baseDoc(4));
  const rt = doc.parts.find(p => p.id === 'R_TRACE'); assert.ok(rt);
  near(rt.p.r * (1 + 0.00393 * (rt.p.temp - 20)), r.W.R, 1e-4, 'R at the trace temperature');
  noFaults(doc, 'tr-series');
  const v = opv(save(doc, 'tr-series')), R = r.W.R, I = 12 / (4 + R);
  near(v.SRC - v.LOAD, I * R, 0.005, 'drop');
});
test('trace action: the AC line test is drawn clean and its loss at the ripple frequency is the engine skin loss of this copper (R(f) / 2 Z0 per metre)', sim, () => {
  const r = TM.trSolve(trS({ mode: 'check', w: 0.5e-3, etch: 0, L: 0.5, fac: 5e6, Iac: 0, pd: 0.2e-3 }));
  const doc = build(TP.traceLineOps(r, [4, 4]), 'tr-line');
  noFaults(doc, 'tr-line');
  const ln = TP.traceLine(r), f = r.T.fac, rdc = PH.RHO / (r.W.w * r.W.t);
  const rEng = Math.sqrt(rdc * rdc + ln.ks * ln.ks * f);
  const lossCalc = 8.686 * rEng * r.T.L / (2 * ln.z0);
  const g = acAt(save(doc, 'tr-line'), 'V1', f, 'V(OUT)');
  const loss = -(g - 20 * Math.log10(0.5));
  console.log(`# trace line: Z0 ${ln.z0.toFixed(2)} Ohm, loss simulated ${loss.toFixed(4)} dB, skin form ${lossCalc.toFixed(4)} dB, gain ${g.toFixed(4)} dB`);
  near(loss, lossCalc, 0.15, 'loss');
});

/* ================================================================ via */
const viS = over => ({ ...VM.viDefaults(), ...over });
test('via: barrel A = pi t (d + t), R = rho h / A, thermal h / (k A), Johnson L (1.18 nH for 0.062 x 0.016 in), IPC-2221 and the unrolled IPC-2152 barrel agree within 3 % for 0.3 mm / 25 um', () => {
  const V = viS({ d: 0.3e-3, tp: 25e-6, h: 1.6e-3 }), o = VM.viaOne(V), A = Math.PI * 25e-6 * 325e-6;
  near(o.A, A, 1e-12, 'A'); near(o.Rv(20), 1.724e-8 * 1.6e-3 / A, 1e-9, 'R'); near(o.thB, 1.6e-3 / (385 * A), 1e-9, 'theta');
  near(o.I2152(20) / o.I2221(20), 1, 0.03, 'two methods');
  const r = VM.viSolve(viS({ d: 0.016 * 0.0254, h: 0.062 * 0.0254 }));
  near(r.L * 1e9, 1.18, 0.02, 'Johnson');
});
test('via: IPC-6012 plating (class 2 20 um, class 3 25 um, microvia 12 um), IPC-2221 land L = a + 2b + c, aspect ratio on the drill, quarter-wave stub', () => {
  assert.equal(VM.platingReq('through', '2'), 20e-6); assert.equal(VM.platingReq('through', '3'), 25e-6); assert.equal(VM.platingReq('micro', '3'), 12e-6);
  const r = VM.viSolve(viS({ d: 0.3e-3, htol: 0.05e-3, ring: 0.05e-3, lvl: 'C', drillAdd: 0.1e-3, h: 1.6e-3 }));
  near(r.padMin, 0.3e-3 + 0.05e-3 + 0.1e-3 + 0.2e-3, 1e-9, 'land');
  near(r.aspect, 1.6 / 0.4, 1e-9, 'aspect');
  const s = VM.viSolve(viS({ depth: 0.2e-3, h: 1.6e-3, back: 'no', er: 4.3 }));
  near(s.fStub, 299792458 / (4 * 1.4e-3 * Math.sqrt(4.3)), 1e-9, 'stub resonance');
  assert.equal(VM.viSolve(viS({ back: 'yes', resid: 0.2e-3 })).stub, 0.2e-3);
  assert.equal(VM.viSolve(viS({ type: 'micro' })).stub, 0, 'a microvia has no stub');
});
test('via: thermal pad array n = (floor((L - d - 2 x 0.15 mm) / p) + 1)^2, copper fill is better than an open via, epoxy tracks the open via', () => {
  const r = VM.viSolve(viS({ padL: 3e-3, padW: 3e-3, pitch: 1e-3, fill: 'open' }));
  const dd = 0.3e-3 + 50e-6, n = Math.floor((3e-3 - dd - 0.3e-3) / 1e-3 + 1e-9) + 1;
  assert.equal(r.A0.n, n * n);
  const open = r.arr(1e-3, 'open').th, epoxy = r.arr(1e-3, 'epoxy').th, cu = r.arr(1e-3, 'cu').th;
  assert.ok(cu < open && open / cu > 1.5 && open / cu < 8, `copper fill x${open / cu}`);
  near(epoxy, open, 0.05, 'epoxy fill');
  assert.ok(r.arr(0.6e-3, 'open').th < open, 'closer vias lower theta');
});
test('via: the stub makes a notch at the quarter wave and no loss far below it', () => {
  const r = VM.viSolve(viS({ tand: 0, depth: 0.2e-3, back: 'no' }));
  assert.ok(VM.s21Stub(r, r.fStub, r.stub) < -12, `${VM.s21Stub(r, r.fStub, r.stub)} dB at the notch`);
  assert.ok(VM.s21Stub(r, r.fStub / 20, r.stub) > -0.1);
});
test('via action: R_VIA at the via temperature and L_VIA in series: drawing clean, DC drop equals I x R', sim, () => {
  const r = VM.viSolve(viS({ I: 3 })), ctx = ctxFor();
  const doc = build(VP.viaSeriesOps(r, ctx), 'via-series', baseDoc(4));
  noFaults(doc, 'via-series');
  near(doc.parts.find(p => p.id === 'L_VIA').p.l, r.L / r.n, 1e-9, 'L');
  const v = opv(save(doc, 'via-series')), R = r.R, I = 12 / (4 + R);
  near(v.SRC - v.LOAD, I * R, 0.01, 'drop');
});
test('via action: the stub test is drawn clean and the AC notch is at the quarter wave', sim, () => {
  const r = VM.viSolve(viS({ depth: 0.2e-3, back: 'no', er: 4.3, tand: 0 }));
  const doc = build(VP.stubTestOps(r, [4, 4]), 'via-stub');
  noFaults(doc, 'via-stub');
  const file = save(doc, 'via-stub'), f0 = r.fStub;
  const o = json(run(['ac', file, '--source', 'V1', '--fstart', String(f0 / 5), '--fstop', String(f0 * 2), '--ppd', '400', '--out', 'json']));
  const s = o.series.find(x => x.name.toLowerCase() === 'v(out)'); assert.ok(s, o.series.map(x => x.name).join());
  let k = 0; s.mag_db.forEach((m, i) => { if (m < s.mag_db[k]) k = i; });
  console.log(`# via stub: notch calculated ${(f0 / 1e9).toFixed(3)} GHz, simulated ${(o.f[k] / 1e9).toFixed(3)} GHz, depth ${s.mag_db[k].toFixed(1)} dB`);
  near(o.f[k], f0, 0.02, 'notch frequency');
  const fq = f0 / 2, sc = acAt(file, 'V1', fq, s.name) - 20 * Math.log10(0.5);
  close(sc, VM.s21Stub(r, fq, r.stub), 0.05, 'S21 below the notch');
});

/* ================================================================ impedance */
const zS = over => ({ ...ZM.zDefaults(), ...over });
test('impedance: microstrip, stripline, CPW with ground and the pairs against the engine calculator (bspice tline-calc, its own Rust code): the same formulas to 4 digits', sim, () => {
  const mk = (variant, p) => { const q = ZM.zLine({ ...zS({ useMask: false, etch: 0 }), ...p }); const j = tlcalc(variant, { w: p.w, h: p.h, t: p.t, er: p.er, ...(p.s ? { s: p.s } : {}) }); return [q, j]; };
  let [q, j] = mk('microstrip', { type: 'micro', w: 0.35e-3, h: 0.2e-3, t: 35e-6, er: 4.3 }); near(q.z, j.z0, 1e-4, 'microstrip Z0'); near(q.ee, j.epsEff, 1e-4, 'microstrip eeff'); near(q.z, 50.709, 1e-3, 'report value');
  [q, j] = mk('stripline', { type: 'strip', w: 0.15e-3, h: 0.2e-3, t: 35e-6, er: 4.2 }); near(q.z, j.z0, 1e-4, 'stripline Z0');
  [q, j] = mk('cpwg', { type: 'cpwg', w: 0.3e-3, s: 0.15e-3, h: 0.2e-3, t: 35e-6, er: 4.3 }); near(q.z, j.z0, 1e-4, 'CPWG Z0'); near(q.ee, j.epsEff, 1e-4, 'CPWG eeff');
  for (const [variant, type, p] of [['microstrip', 'dmicro', { w: 0.15e-3, s: 0.2e-3, h: 0.1e-3, t: 35e-6, er: 4.2 }], ['stripline', 'dstrip', { w: 0.12e-3, s: 0.2e-3, h: 0.2e-3, t: 18e-6, er: 4.2 }]]) {
    const d = tlcalc(variant, p, true), qq = ZM.zLine({ ...zS({ useMask: false, etch: 0 }), type, ...p });
    near(qq.z, d.zdiff, 1e-4, type + ' Zdiff'); near(qq.ze / 2, d.zcm, 1e-4, type + ' Zcm'); near(qq.zo, d.z0o, 1e-4, type + ' Zodd');
  }
  near(ZM.zLine({ ...zS({ useMask: false, etch: 0 }), type: 'dmicro', w: 0.15e-3, s: 0.2e-3, h: 0.1e-3, t: 35e-6, er: 4.2 }).z, 99.637, 1e-3, 'report: coupled microstrip 99.637 Ohm');
});
test('impedance: Djordjevic-Sarkar returns the given pair at its reference frequency and falls with frequency, Hammerstad roughness 1.88 at 5 GHz for Rq 1.8 um, KJ dispersion raises eeff', () => {
  const m = ZM.dsModel(4.3, 0.018, 1e9, 1e9); near(m.er, 4.3, 1e-9, 'er at fref'); near(m.tand, 0.018, 1e-9, 'tand at fref');
  assert.ok(ZM.dsModel(4.3, 0.018, 1e9, 10e9).er < 4.3 && ZM.dsModel(4.3, 0.018, 1e9, 1e8).er > 4.3);
  near(ZM.rough(5e9, 1.8e-6, 'hj'), 1.88, 0.005, 'Hammerstad K'); assert.ok(ZM.rough(1e9, 0, 'hj') === 1 && ZM.rough(60e9, 1.8e-6, 'gr') < 2.0001);
  const q = ZM.zLine(zS({ useMask: false, etch: 0 }));
  assert.ok(ZM.kjDisp(q.ee, 4.3, q.u, 10e9, 0.2e-3) > q.ee && ZM.kjDisp(q.ee, 4.3, q.u, 1e6, 0.2e-3) - q.ee < 1e-3);
});
test('impedance: solder mask lowers Z by about 1 Ohm on 20 um over a 50 Ohm line, the width solve reaches the target, the Monte Carlo is seeded', () => {
  const r = ZM.zSolve(zS({ mode: 'size', zt: 50 }));
  close(r.zNoMask.z - r.z0.z, 1.1, 0.4, 'mask effect (report 1.1 Ohm)');
  near(r.z0.z, 50, 0.01, 'width solve');
  const r2 = ZM.zSolve(zS({ mode: 'size', zt: 50 }));
  assert.deepEqual(r.zs.slice(0, 5), r2.zs.slice(0, 5)); assert.ok(r.yieldP > 0.5 && r.yieldP <= 1);
  assert.ok(r.sens.some(s => s[0] === 'Dielectric height' && Math.abs(s[2]) > 1), 'dielectric height spread matters');
  const d = ZM.zSolve(zS({ type: 'dmicro', ...ZM.ZTYPE.dmicro, mode: 'size' }));
  near(d.z0.z, 100, 0.01, 'pair width solve'); near(d.kc, (d.z0.ze - d.z0.zo) / (d.z0.ze + d.z0.zo), 1e-12, 'coupling');
  assert.ok(ZM.zSolve(zS({ mode: 'size', zt: 2 })).reach === false);
});
test('impedance Simple view: the pair uses the engine model (tline_diff), values of bspice tline-calc', () => {
  const d = byId('impedance'), s = c => ({ v: { ...Object.fromEntries(d.fields.map(f => [f.key, f.value])), w: 0.15e-3, h: 0.1e-3, s: 0.2e-3, t: 35e-6, er: 4.2 }, c: { type: 'dmicro', ...c } });
  const r = d.solve(s({}));
  near(r.extra.zd, 99.637, 1e-3, 'Zdiff');
});
test('impedance action: the TDR test is drawn clean and the first plateau is Z0 / (50 + Z0) of the engine line', sim, () => {
  const r = ZM.zSolve(zS({ mode: 'check', len: 0.3 })), ls = ZP.lineSpec(r);
  const doc = build(ZP.tdrOps(r, [4, 4]), 'z-tdr'); noFaults(doc, 'z-tdr');
  const tr = tran(save(doc, 'z-tdr'), 4 * ls.td, ls.td / 60);
  const vin = tr.col('V(IN)'), k = tr.t.findIndex(t => t >= 0.3 * ls.td);
  const z = 50 * vin[k] / (1 - vin[k]);
  console.log(`# TDR: engine line ${ls.z0.toFixed(3)} Ohm, plateau gives ${z.toFixed(3)} Ohm`);
  near(z, ls.z0, 0.005, 'Z0 from the TDR plateau');
  assert.equal(ls.variant, 'microstrip');
});
test('impedance action: the AC line test loses what the engine skin and dielectric model gives, a pair and a buried line place as the ideal variant', sim, () => {
  const r = ZM.zSolve(zS({ mode: 'check', len: 0.3, f: 2e9 }));
  const doc = build(ZP.lineAcOps(r, [4, 4]), 'z-ac'); noFaults(doc, 'z-ac');
  const g = acAt(save(doc, 'z-ac'), 'V1', 2e9, 'V(OUT)') - 20 * Math.log10(0.5);
  const calc = ZM.engineLossDb(r.p);
  console.log(`# impedance AC: simulated loss ${(-g).toFixed(4)} dB, engine model ${calc.toFixed(4)} dB`);
  near(-g, calc, 0.1, 'loss');
  for (const type of ['dmicro', 'emb', 'dstrip']) { const q = ZM.zSolve(zS({ type, ...ZM.ZTYPE[type], mode: 'check' })), ls = ZP.lineSpec(q); assert.equal(ls.variant, 'ideal', type); noFaults(build(ZP.lineAcOps(q, [4, 4]), 'z-' + type), 'z-' + type); }
});
test('impedance action: apply sets the selected tline to this geometry and leaves other parts alone', sim, () => {
  const r = ZM.zSolve(zS({ mode: 'check' }));
  const doc = build(ZP.tdrOps(r, [4, 4]), 'z-apply');
  const tl = doc.parts.find(p => p.type === 'tline');
  const ops = ZP.applyOps(ZM.zSolve(zS({ mode: 'check', w: 0.5e-3, h: 0.3e-3 })), [{ id: tl.id, type: 'tline' }, { id: 'RS', type: 'res' }]);
  const d2 = build(ops, 'z-apply2', doc), t2 = d2.parts.find(p => p.id === tl.id);
  near(t2.p.w, 0.5e-3, 1e-12, 'w'); near(t2.p.h, 0.3e-3, 1e-12, 'h'); assert.equal(d2.parts.find(p => p.id === 'RS').p.r, 50);
});

/* ================================================================ wire */
const wS = over => ({ ...WM.wDefaults(), ...over });
const solidGeom = awg => WM.wGeom({ cond: 'solid', size: 'awg', awg });
test('wire: heat-balance ampacity against NEC Table 310.17 (single conductor in free air, 30 C ambient): 12 AWG 30 / 35 / 40 A at 60 / 75 / 90 C, 14 AWG 35 A, 10 AWG 55 A at 90 C, within 8 %', () => {
  const amp = (awg, rating) => WM.wAmp(solidGeom(awg), { ins: 'pvc70', wall: 0.5e-3, Ta: 30, emis: 0.9 }, rating);
  for (const [awg, t, nec] of [[12, 60, 30], [12, 75, 35], [12, 90, 40], [14, 90, 35], [10, 90, 55]]) near(amp(awg, t), nec, 0.08, `${awg} AWG at ${t} C`);
  const W = wS({ ins: 'pvc105', Ta: 40, wall: 0.4e-3 }), g = solidGeom(18);
  near(WM.wTemp(g, WM.wAmp(g, W, 105), W), 105, 1e-4, 'conductor at the rating');
  assert.ok(WM.wTemp(g, 10, W) > WM.wTemp(g, 5, W));
});
test('wire: NEC 310.15(C)(1) bundle factors, IEC 60949 adiabatic k, Preece and exact skin effect (Bessel) of a round wire', () => {
  for (const [n, f] of [[3, 1], [4, 0.8], [6, 0.8], [7, 0.7], [9, 0.7], [10, 0.5], [20, 0.5], [21, 0.45], [31, 0.4], [50, 0.35]]) assert.equal(WM.necF(n), f, `${n} wires`);
  near(WM.skinRatio(5), 2.768, 0.002, 'Bessel at radius / delta = 5'); near(WM.skinRatio(5), 5 / 2 + 0.25 + 3 / (32 * 5), 0.002, 'asymptote');
  close(WM.skinRatio(0.01), 1, 1e-4, 'low frequency'); near(WM.skinRatio(9.0001) / WM.skinRatio(8.9999), 1, 2e-3, 'series meets the asymptote');
  const r = WM.wSolve(wS({ cond: 'solid', size: 'awg', awg: 30, If: 14.7, tclear: 1, Ta: 25, I: 0.1 }));
  near(r.tMelt, 1, 0.12, 'Onderdonk 30 AWG fuses in 1 s at 14.7 A');
  near(r.preece, 10244 * Math.pow(Math.sqrt(4 * r.g.A / Math.PI) / 0.0254, 1.5), 1e-9, 'Preece');
});
test('wire: drop uses the hot resistance and the round trip, a bundle derates the ampacity, the smallest size meets both ampacity and drop', () => {
  const r = WM.wSolve(wS({ cond: 'solid', size: 'awg', awg: 18, I: 5, L: 2, nb: 1, run: 'rt', Vs: 12 }));
  near(r.R, PH.rhoT(r.Tc) * 4 / r.g.A, 1e-9, 'R over 4 m at the conductor temperature');
  near(r.drop, 5 * r.R, 1e-12, 'drop');
  const b = WM.wSolve(wS({ cond: 'solid', size: 'awg', awg: 18, I: 5, L: 2, nb: 10 }));
  near(b.amp / r.amp, 0.5, 1e-9, 'ten wires'); assert.ok(b.Tc > r.Tc);
  assert.ok(r.okSize(r.best).ok && (r.best === 40 || !r.okSize(r.best + 1).ok), 'smallest size');
  assert.ok(r.need > 0, 'a metric size');
});
test('wire action: R_WIRE at the conductor temperature in series with the wire: drawing clean, drop equals the calculator', sim, () => {
  const r = WM.wSolve(wS({ cond: 'solid', size: 'awg', awg: 22, L: 1.5, I: 3, nb: 1, Ta: 25 })), ctx = ctxFor();
  const doc = build(WP.wireSeriesOps(r, ctx), 'wire-series', baseDoc(4)); noFaults(doc, 'wire-series');
  const v = opv(save(doc, 'wire-series')), R = r.R, I = 12 / (4 + R);
  near(v.SRC - v.LOAD, I * R, 0.005, 'drop');
});
test('wire action: the fault test is drawn clean and the fast fuse opens at 0.7 irated^2 / If^2 (the engine I2t model)', sim, () => {
  const r = WM.wSolve(wS({ cond: 'solid', size: 'awg', awg: 18, I: 8, If: 150, Vs: 12, nb: 1, Ta: 25 }));
  const doc = build(WP.faultTestOps(r, [4, 4]), 'wire-fault'); noFaults(doc, 'wire-fault');
  const tr = tran(save(doc, 'wire-fault'), 6 * r.tFuse, r.tFuse / 200), i = tr.col('I(F1)');
  const peak = Math.max(...i.map(Math.abs)), k = i.findIndex((x, n) => n > 5 && Math.abs(x) < 0.3 * peak);
  const t = tr.t[k];
  let i2t = 0; for (let n = 1; n < k; n++) i2t += i[n] * i[n] * (tr.t[n] - tr.t[n - 1]);
  console.log(`# fault i2t ${i2t.toFixed(1)} A2s against ${(0.7 * r.fuse * r.fuse).toFixed(1)}`);
  console.log(`# fault: fuse ${r.fuse} A, opens at ${(t * 1e3).toFixed(3)} ms, calculated ${(r.tFuse * 1e3).toFixed(3)} ms, peak ${peak.toFixed(1)} A`);
  near(t, r.tFuse, 0.25, 'opening time');
  assert.ok(t < r.tIns, 'it opens before the insulation limit');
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

test('measurements: Insert in wire (trace, via, wire) checks the current and the drop of the placed part against the calculator, and fails when the wire carries more than its design current', sim, () => {
  const cases = [
    ['trace', () => { const r = TM.trSolve(trS({ I: 3, dT: 10, L: 0.1, Ta: 25 })); return [r, TP.traceSeriesOps(r, ctxFor()), TP.traceSeriesOpen(r)]; }],
    ['via', () => { const r = VM.viSolve(viS({ I: 3 })); return [r, VP.viaSeriesOps(r, ctxFor()), VP.viaSeriesOpen(r)]; }],
    ['wire', () => { const r = WM.wSolve(wS({ cond: 'solid', size: 'awg', awg: 22, L: 1.5, I: 3, nb: 1, Ta: 25 })); return [r, WP.wireSeriesOps(r, ctxFor()), WP.wireSeriesOpen(r)]; }],
  ];
  for (const [name, mk] of cases) {
    const [r, ops, open] = mk();
    assert.equal(open.analysis.kind, 'op', name);
    // 12 V behind the part and 4 ohm: just under 3 A
    allPass(measureOpen(save(build(ops, name + '-m', baseDoc(4)), name + '-m'), open), name + ' at the design current');
    // 2 ohm: 6 A in a part designed for 3 A
    const bad = measureOpen(save(build(ops, name + '-m2', baseDoc(2)), name + '-m2'), open);
    assert.ok(bad.every(x => !x.pass), name + ' over its design current must fail both ' + JSON.stringify(bad));
  }
});
test('measurements: trace Place line and run AC reads the calculator loss at the ripple frequency', sim, () => {
  const r = TM.trSolve(trS({ mode: 'check', w: 0.5e-3, etch: 0, L: 0.5, fac: 5e6, Iac: 0, pd: 0.2e-3 }));
  const open = TP.traceLineOpen(r), doc = build(TP.traceLineOps(r, [4, 4]), 'trm'); noFaults(doc, 'trm');
  allPass(measureOpen(save(doc, 'trm'), open), 'trace line');
});
test('measurements: via stub test reads the calculator S21 below the notch and the notch at the quarter wave', sim, () => {
  const r = VM.viSolve(viS({ depth: 0.2e-3, back: 'no', er: 4.3, tand: 0 })), open = VP.stubOpen(r);
  assert.equal(open.measurements.length, 2, 'the sweep reaches the notch');
  const doc = build(VP.stubTestOps(r, [4, 4]), 'vim'); noFaults(doc, 'vim');
  allPass(measureOpen(save(doc, 'vim'), open), 'via stub');
});
test('measurements: impedance TDR reads the Z0 plateau and the far end delay, the AC line the loss, for every geometry', sim, () => {
  for (const type of ['micro', 'strip', 'cpwg', 'emb', 'dmicro', 'dstrip']) {
    const r = ZM.zSolve(zS({ type, ...(ZM.ZTYPE[type] ?? {}), mode: 'check', len: 0.3, f: 2e9 }));
    let doc = build(ZP.tdrOps(r, [4, 4]), 'zt-' + type); noFaults(doc, 'zt-' + type);
    allPass(measureOpen(save(doc, 'zt-' + type), ZP.tdrOpen(r)), 'TDR ' + type);
    doc = build(ZP.lineAcOps(r, [4, 4]), 'za-' + type); noFaults(doc, 'za-' + type);
    allPass(measureOpen(save(doc, 'za-' + type), ZP.lineAcOpen(r)), 'AC ' + type);
  }
});
test('measurements: wire fault test reads the fault current, the fuse closed at 0.6 and open at 1.4 of the opening time and before the insulation limit', sim, () => {
  const r = WM.wSolve(wS({ cond: 'solid', size: 'awg', awg: 18, I: 8, If: 150, Vs: 12, nb: 1, Ta: 25 }));
  const doc = build(WP.faultTestOps(r, [4, 4]), 'wfm'); noFaults(doc, 'wfm');
  allPass(measureOpen(save(doc, 'wfm'), WP.faultOpen(r)), 'fault test');
});
