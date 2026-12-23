// PCB and units calculators (trace, via, impedance, wire, db) against outside references, and their circuit actions
// proved through the headless bspice (check-drawing, then op / tran against the calculator's number).
// Run: node --test ui/tests/calc-pcb.test.mjs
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
const T = await vite.ssrLoadModule('/src/calc/defs/trace.ts');
const V = await vite.ssrLoadModule('/src/calc/defs/via.ts');
const Z = await vite.ssrLoadModule('/src/calc/defs/impedance.ts');
const W = await vite.ssrLoadModule('/src/calc/defs/wire.ts');
const D = await vite.ssrLoadModule('/src/calc/defs/db.ts');
const { applyOp } = await vite.ssrLoadModule('/src/editor/docops.ts');

const byId = id => CALCS.find(c => c.id === id);
/** the def's default state, with overrides */
function st(id, v = {}, c = {}, solve) {
  const d = byId(id);
  return { v: { ...Object.fromEntries(d.fields.map(f => [f.key, f.value])), ...v }, c: { ...Object.fromEntries((d.choices || []).map(x => [x.key, x.value])), ...c }, solve };
}
const out = (r, label) => r.outputs.find(o => o.label === label);
const near = (a, b, tolPct, msg) => assert.ok(Math.abs(a / b - 1) * 100 <= tolPct, `${msg || ''} ${a} vs ${b} (${(Math.abs(a / b - 1) * 100).toFixed(2)} % off, allowed ${tolPct} %)`);

// the simulator: BSPICE=<path>, else the tree's own build (target/release); the first one that
// has the drawing check (an old build has no `app --file`). None: the simulation tests are skipped with a message.
const exeCandidates = [process.env.BSPICE, path.join(here, '..', '..', 'target', 'release', 'bspice.exe'), path.join(here, '..', '..', 'target', 'release', 'bspice')].filter(Boolean);
const EXE = exeCandidates.find(p => { try { return fs.existsSync(p) && /check-drawing/.test(execFileSync(p, ['app', 'help'], { env: { ...process.env, BSPICE_PORT: '1' }, encoding: 'utf8', timeout: 20000, stdio: ['ignore', 'pipe', 'pipe'] })); } catch { return false; } });
const TMP = fs.mkdtempSync(path.join(process.env.CALC_TEST_TMP || (fs.existsSync('D:/BetterSPICE-temp') ? 'D:/BetterSPICE-temp' : os.tmpdir()), 'calc-pcb-'));
after(() => fs.rmSync(TMP, { recursive: true, force: true }));
const noExe = EXE ? false : 'no bspice built from this tree (set BSPICE, or cargo build --release -p bs-cli)';
const env = { ...process.env, BSPICE_PORT: '1' };
const run = (args, timeout = 60000) => execFileSync(EXE, args, { env, timeout, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1 << 26 });

test('the five calculators are registered in their groups with icon, blurb, keywords, source', () => {
  for (const [id, g] of [['trace', 'PCB'], ['via', 'PCB'], ['impedance', 'PCB'], ['wire', 'PCB'], ['db', 'Units']]) {
    const d = byId(id);
    assert.ok(d, id); assert.equal(d.group, g);
    assert.ok(d.icon.includes('<') && d.blurb.length > 20 && d.keywords.length >= 6 && d.source.length > 50, id);
    const r = d.solve(st(id));
    assert.ok(r.outputs.length >= 4, id);
    for (const o of r.outputs) assert.ok(typeof o.text === 'string' && !/NaN|Infinity/.test(o.text), `${id} ${o.label} ${o.text}`);
    // every visual builds from the defaults
    assert.ok(d.visuals(st(id), r).length >= 1, id);
  }
});

test('UI text has no em dashes, semicolons or exclamation marks', () => {
  const bad = /[—;!]/;
  for (const id of ['trace', 'via', 'impedance', 'wire', 'db']) {
    const d = byId(id), s = st(id), r = d.solve(s);
    const texts = [d.title, d.blurb, d.source, ...d.fields.flatMap(f => [f.label, f.note || '']), ...(d.choices || []).flatMap(c => [c.label, ...c.options.map(o => o.label)]),
      ...r.outputs.flatMap(o => [o.label, o.text || '']), ...(r.warnings || []), ...d.formulas(s).items.flatMap(i => Object.values(i)),
      ...d.actions?.flatMap(a => [typeof a.label === 'string' ? a.label : '', a.open?.note || '']) ?? []];
    for (const t of texts) assert.ok(!bad.test(t), `${id}: ${t}`);
  }
});

/* ------------------------------------------------------------------------------------------------ trace */
test('IPC-2221: widths against the chart formula by hand (1 oz outer, 10 C): 1 A 11.8 mil, 3 A 53.8 mil', () => {
  // by hand: A = (I / (0.048 dT^0.44))^(1/0.725) mil^2, W = A / 1.378
  const hand = I => Math.pow(I / (0.048 * Math.pow(10, 0.44)), 1 / 0.725) / 1.378;
  near(hand(1), 11.8, 1); near(hand(3), 53.8, 1);
  for (const I of [1, 3, 5]) {
    const r = byId('trace').solve(st('trace', { I, dT: 10 }));
    near(r.extra.wMil, hand(I), 0.01, `I=${I}`);
    near(r.v.w * 1e3, hand(I) * 0.0254, 0.01);
  }
});
test('IPC-2221 inner layer needs more copper (k 0.024) and 2 oz halves the width', () => {
  const o = byId('trace').solve(st('trace', { I: 3 })).extra.wMil;
  const i = byId('trace').solve(st('trace', { I: 3 }, { layer: 'int' })).extra.wMil;
  const o2 = byId('trace').solve(st('trace', { I: 3 }, { oz: '2' })).extra.wMil;
  near(i / o, Math.pow(0.048 / 0.024, 1 / 0.725), 0.01);
  near(o2 / o, 0.5, 0.01);
});
test('solving the current from the width returns the current the width was made for', () => {
  const a = byId('trace').solve(st('trace', { I: 4.2, dT: 20 }));
  const b = byId('trace').solve(st('trace', { w: a.v.w, dT: 20, I: 0.1 }, {}, 'I'));
  near(b.v.I, 4.2, 0.01);
  assert.equal(b.outputs.find(x => x.accent).label, 'Max current');
  // the same through the 2152 fit
  const c = byId('trace').solve(st('trace', { I: 4.2, dT: 20 }, { method: 'ipc2152', layer: 'int', oz: '2' }));
  const d = byId('trace').solve(st('trace', { w: c.v.w, dT: 20, I: 0.1 }, { method: 'ipc2152', layer: 'int', oz: '2' }, 'I'));
  near(d.v.I, 4.2, 0.01);
});
test('IPC-2152 fit (Brooks and Adam): dT = 215.3 I^2 W^-1.15 Th^-1 outside, internal fit by weight; plane lowers the rise', () => {
  near(T.rise2152(1, 10, 1.4, false, 1), 215.3 * Math.pow(10, -1.15) / 1.4, 0.001);
  near(T.rise2152(2, 20, 1.378, true, 1), 200 * Math.pow(2, 1.9) * Math.pow(20, -1.1) * Math.pow(1.378, -1.52), 0.001);
  near(T.rise2152(2, 20, 2.756, true, 2), 300.3 * 4 * Math.pow(20, -1.15) * Math.pow(2.756, -1.52), 0.001);
  const free = byId('trace').solve(st('trace', { I: 5 }, { method: 'ipc2152' })).extra.wMil;
  const plane = byId('trace').solve(st('trace', { I: 5 }, { method: 'ipc2152', plane: 'adj' })).extra.wMil;
  assert.ok(plane < free, 'a plane lets the trace be narrower');
  const thin = byId('trace').solve(st('trace', { I: 5, tb: 0.8e-3 }, { method: 'ipc2152' })).extra.wMil;
  assert.ok(thin > free, 'a thin board needs a wider trace');
  // the fit and the chart formula agree to the order of magnitude: the same current needs a width within a factor 2
  const w21 = byId('trace').solve(st('trace', { I: 5 })).extra.wMil;
  assert.ok(free / w21 > 0.5 && free / w21 < 2, `${free} vs ${w21}`);
});
test('copper resistance: 1 oz, 10 mil wide, 1 inch = 49 mOhm at 20 C, +0.393 %/K, drop and loss follow', () => {
  const r = byId('trace').solve(st('trace', { w: 10 * 2.54e-5, L: 0.0254, Ta: 20, dT: 0.0001 + 0, I: 0.001 }, {}, 'I'));
  // dT tiny so T = 20 C
  near(r.extra.R, 1.724e-8 * 0.0254 / (10 * 2.54e-5 * 35.0e-6), 0.5);
  near(r.extra.R, 0.0493, 1.5, 'about 49 mOhm per inch of 10 mil 1 oz copper');
  const hot = byId('trace').solve(st('trace', { I: 3, dT: 50, Ta: 20, L: 0.1 }));
  const cold = byId('trace').solve(st('trace', { I: 3, dT: 50, Ta: 20, L: 0.1 }));
  near(hot.extra.R, cold.extra.R, 0.001);
  const r20 = 1.724e-8 * 0.1 / (hot.v.w * hot.extra.tM);
  near(hot.extra.R / r20, 1 + 0.00393 * 50, 0.01, 'tempco at 70 C');
  near(hot.extra.drop, 3 * hot.extra.R, 0.001); near(hot.extra.loss, 9 * hot.extra.R, 0.001);
});
test('IPC-2221 warnings: above 35 A, wider than 400 mil, rise outside 10 to 100', () => {
  const w = x => byId('trace').solve(st('trace', x)).warnings.join(' | ');
  assert.match(w({ I: 40 }), /35 A/); assert.match(w({ I: 60, dT: 10 }), /400 mil/); assert.match(w({ dT: 5 }), /10 to 100/);
  assert.equal(w({ I: 2 }), '');
  assert.doesNotMatch(byId('trace').solve(st('trace', { I: 40 }, { method: 'ipc2152' })).warnings.join(' '), /35 A/);
});

/* ------------------------------------------------------------------------------------------------ via */
test('via: Johnson inductance 5.08 h (ln(4h/d)+1) nH, h 0.062 in d 0.016 in = 1.18 nH (his book: about 1.2 nH)', () => {
  const m = V.viaModel({ d: 0.016 * 0.0254, tp: 25e-6, h: 0.062 * 0.0254, D1: 0.03 * 0.0254, D2: 0.05 * 0.0254, er: 4.4, T: 20, dT: 10 });
  near(m.L * 1e9, 5.08 * 0.062 * (Math.log(4 * 0.062 / 0.016) + 1), 0.001);
  near(m.L * 1e9, 1.2, 3);
});
test('via: 0.3 mm hole, 25 um plating, 1.6 mm: R about 1.1 mOhm, C by Johnson, IPC-2221 about 1.9 A', () => {
  const r = byId('via').solve(st('via', { n: 1 }));
  near(r.extra.R, 1.724e-8 * (1 + 0.00393 * 15) * 1.6e-3 / (Math.PI * 25e-6 * 325e-6), 0.01); // copper at 25 + 10 C
  near(r.extra.R * 1e3, 1.14, 1.5);
  near(r.extra.C * 1e12, 1.41 * 4.5 * (1.6 / 25.4) * (0.6 / 25.4) / ((1.0 - 0.6) / 25.4), 0.01);
  near(r.extra.Imax, 0.048 * Math.pow(10, 0.44) * Math.pow(Math.PI * 25e-6 * 325e-6 / (2.54e-5 * 2.54e-5), 0.725), 0.01);
  near(r.extra.Imax, 1.9, 4);
  near(r.extra.Rth, 1.6e-3 / (385 * Math.PI * 25e-6 * 325e-6), 0.01);
});
test('via: number of vias for a current, parallel vias divide R and L and add C', () => {
  const one = byId('via').solve(st('via', { I: 5, n: 1 }));
  const need = byId('via').solve(st('via', { I: 5 }, {}, 'n'));
  assert.equal(need.v.n, Math.ceil(5 / one.extra.Imax));
  assert.ok(one.warnings.some(w => /per via is more than/.test(w)));
  assert.ok(!need.warnings.some(w => /per via is more than/.test(w)));
  const four = byId('via').solve(st('via', { I: 1, n: 4 }));
  near(four.extra.Rn, one.extra.R / 4, 0.001); near(four.extra.Ln, one.extra.L / 4, 0.001); near(four.extra.Cn, one.extra.C * 4, 0.001);
});

/* ------------------------------------------------------------------------------------------------ impedance */
test('microstrip: alumina er 9.8, w/h 0.98 is the textbook 50 ohm line (Wadell, Pozar), eeff about 6.5', () => {
  const m = Z.microstrip(0.98e-3, 1e-3, 0, 9.8);
  near(m.z0, 50, 2.5); assert.ok(m.eeff > 6.3 && m.eeff < 6.8, `eeff ${m.eeff}`);
});
test('microstrip: 50 ohm on 1.6 mm FR-4 (er 4.5) is about 3 mm wide', () => {
  const s = st('impedance', { h: 1.6e-3, er: 4.5, t: 35e-6, zt: 50 }, { type: 'micro' }, 'w');
  const r = byId('impedance').solve(s);
  assert.ok(r.v.w > 2.8e-3 && r.v.w < 3.2e-3, `w = ${r.v.w * 1e3} mm`);
  near(out(r, 'Z0').value, 50, 0.01);
  // IPC-2141 closed form agrees within 4 % there
  near(Z.ipc2141Micro(r.v.w, 1.6e-3, 35e-6, 4.5), 50, 4);
});
test('microstrip against the engine calculator (bspice tline-calc, its own Rust code): within 0.1 %', { skip: noExe }, () => {
  for (const [w, h, t, er] of [[3e-3, 1.6e-3, 35e-6, 4.5], [0.35e-3, 0.2e-3, 35e-6, 4.3], [0.15e-3, 0.1e-3, 17.5e-6, 3.66]]) {
    const j = JSON.parse(run(['tline-calc', 'microstrip', `w=${w}`, `h=${h}`, `t=${t}`, `er=${er}`]));
    const m = Z.microstrip(w, h, t, er);
    near(m.z0, j.z0, 0.1, `z0 ${w}`); near(m.eeff, j.epsEff, 2, `eeff ${w}`);
  }
});
test('stripline: Cohn elliptic form (zero thickness) agrees with the thick-strip formula to 2 %, Wheeler wire form joins at w/b 0.35', () => {
  const K = k => { let a = 1, g = Math.sqrt(1 - k * k); for (let i = 0; i < 30; i++) { [a, g] = [(a + g) / 2, Math.sqrt(a * g)]; } return Math.PI / (2 * a); };
  const cohn = (w, b, er) => { const k = 1 / Math.cosh(Math.PI * w / (2 * b)); return 30 * Math.PI / Math.sqrt(er) * K(k) / K(Math.sqrt(1 - k * k)); };
  for (const [wb, er] of [[0.4, 4.2], [0.6, 4.2], [1, 1], [2, 3]]) {
    const b = 1e-3, h = b / 2, m = Z.stripline(wb * b, h, 1e-9, er);
    near(m.z0, cohn(wb * b, b, er), 2, `w/b ${wb}`);
  }
  // 0.35 border: both sides within 2 % of each other
  const b = 1e-3, below = Z.stripline(0.349 * b, b / 2, 1e-9, 4), above = Z.stripline(0.351 * b, b / 2, 1e-9, 4);
  near(below.z0, above.z0, 2.5);
  // IPC-2141 stripline closed form, w/b < 0.35: Z0 = 60/sqrt(er) ln(4b / (0.67 pi (0.8 w + t)))
  const w = 0.2e-3, t = 35e-6, bb = 1.0e-3, er = 4.2, h = (bb - t) / 2;
  near(Z.stripline(w, h, t, er).z0, 60 / Math.sqrt(er) * Math.log(4 * bb / (0.67 * Math.PI * (0.8 * w + t))), 4);
  assert.equal(Z.stripline(w, h, t, er).eeff, er);
});
test('stripline against the engine calculator (bspice tline-calc), 3 %', { skip: noExe }, () => {
  for (const [w, h, t, er] of [[0.15e-3, 0.2e-3, 35e-6, 4.2], [0.3e-3, 0.2e-3, 35e-6, 4.2]]) {
    const j = JSON.parse(run(['tline-calc', 'stripline', `w=${w}`, `h=${h}`, `t=${t}`, `er=${er}`]));
    near(Z.stripline(w, h, t, er).z0, j.z0, 3, `w ${w}`);
  }
});
test('buried microstrip: cover 0 is the surface line, a deep cover is the line in solid dielectric', () => {
  const s = Z.microstrip(0.3e-3, 0.2e-3, 35e-6, 4.3), e0 = Z.embedded(0.3e-3, 0.2e-3, 35e-6, 4.3, 0), deep = Z.embedded(0.3e-3, 0.2e-3, 35e-6, 4.3, 5e-3);
  near(e0.z0, s.z0, 0.001); near(deep.eeff, 4.3, 0.01);
  assert.ok(deep.z0 < s.z0, 'a cover lowers the impedance');
});
test('delay: FR-4 stripline er 4.5 is 180 ps/in (the usual figure), er 4 is 6.67 ps/mm', () => {
  const r = byId('impedance').solve(st('impedance', { er: 4.5 }, { type: 'strip' }));
  near(out(r, 'Delay per inch').value, 180, 0.5);
  const r4 = byId('impedance').solve(st('impedance', { er: 4 }, { type: 'strip' }));
  near(out(r4, 'Delay per mm').value, 6.67, 0.2);
  // L' and C' reproduce Z0 and the velocity: sqrt(L'/C') = Z0, 1/sqrt(L'C') = c/sqrt(eeff)
  const z = out(r4, 'Z0').value, L = out(r4, 'L per length').value, C = out(r4, 'C per length').value;
  near(Math.sqrt(L / C), z, 0.01); near(1 / Math.sqrt(L * C), 299792458 / 2, 0.01);
});
test('differential pair: the engine coupled-line model (bspice tline-calc), wider spacing tends to 2 Z0, solve the width for 100 ohm', () => {
  const s = st('impedance', { h: 0.2e-3, er: 4.3, s: 0.15e-3, zt: 100 }, { type: 'dmicro' }, 'w');
  const r = byId('impedance').solve(s);
  near(out(r, 'Differential Zdiff').value, 100, 0.01);
  near(out(r, 'Odd mode Zodd').value, 50, 0.01);
  const far = byId('impedance').solve(st('impedance', { s: 20e-3 }, { type: 'dmicro' }));
  near(out(far, 'Differential Zdiff').value, 2 * out(far, 'Single-ended Z0').value, 0.1);
  // bspice tline-calc microstrip --diff w=0.35e-3 s=20e-3 h=0.2e-3 t=35e-6 er=4.3: zdiff 101.4086
  near(out(far, 'Differential Zdiff').value, 101.40864013533356, 0.01);
  // stripline pair, er 4.2, w 0.1 mm, gap 0.15 mm, h 0.2 mm: zdiff 98.2136
  const sl = byId('impedance').solve(st('impedance', { h: 0.2e-3, er: 4.2, w: 0.1e-3, s: 0.15e-3, t: 35e-6 }, { type: 'dstrip' }));
  near(out(sl, 'Differential Zdiff').value, 98.21356412194156, 0.01);
});
test('differential microstrip against the engine calculator (Kirschning-Jansen), within 0.1 %', { skip: noExe }, () => {
  for (const [w, s, h, er] of [[0.15e-3, 0.15e-3, 0.1e-3, 4.2], [0.2e-3, 0.2e-3, 0.15e-3, 4.3]]) {
    const j = JSON.parse(run(['tline-calc', 'microstrip', '--diff', `w=${w}`, `s=${s}`, `h=${h}`, `t=35e-6`, `er=${er}`]));
    const zd = byId('impedance').solve(st('impedance', { w, s, h, er, t: 35e-6 }, { type: 'dmicro' })).extra.zd;
    const ref = j.zdiff ?? j.zDiff ?? j.z_diff;
    assert.ok(ref > 20, JSON.stringify(j).slice(0, 200));
    near(zd, ref, 0.1, `w ${w}`);
  }
});
test('impedance warnings: outside the Hammerstad range, unreachable target', () => {
  assert.ok(byId('impedance').solve(st('impedance', { w: 2e-3, h: 1e-5 }, { type: 'micro' })).warnings.some(w => /0.01 to 100/.test(w)));
  const r = byId('impedance').solve(st('impedance', { zt: 0.5 }, { type: 'micro' }, 'w'));
  assert.ok(r.warnings.some(w => /No width/.test(w)));
});

/* ------------------------------------------------------------------------------------------------ wire */
test('AWG against ASTM B258 resistance (ohm per km at 20 C) and diameters', () => {
  for (const [awg, rkm, dmm] of [[10, 3.277, 2.588], [14, 8.286, 1.628], [22, 52.96, 0.6439], [24, 84.22, 0.5106], [30, 338.6, 0.2546]]) {
    const r = byId('wire').solve(st('wire', { awg, L: 1000, T: 20 }));
    near(r.extra.Rm * 1000, rkm, 0.6, `AWG ${awg} ohm/km`);
    near(W.awgDiaMm(awg), dmm, 0.2, `AWG ${awg} diameter`);
  }
  near(W.awgDiaMm(-3), 11.684, 0.2, '4/0 AWG');
});
test('wire: mm2 mode, stranded wire (7 x AWG 30 is about AWG 22 area), temperature', () => {
  const a = byId('wire').solve(st('wire', { area: 1.5e-6, L: 10 }, { size: 'mm2' }));
  near(a.extra.Rm, 1.7241e-8 / 1.5e-6, 0.01); near(a.extra.R, a.extra.Rm * 10, 0.001);
  const str = byId('wire').solve(st('wire', { ns: 7, sawg: 30, L: 1 }, { cond: 'str' }));
  near(str.extra.A, 7 * W.awgAreaMm2(30), 0.001);
  near(str.extra.awgEq, 21.9, 1.5);
  near(str.extra.Rm, 1.7241e-8 * 1.02 / (7 * W.awgAreaMm2(30) * 1e-6), 0.01);
  const hot = byId('wire').solve(st('wire', { awg: 22, T: 100 })), cold = byId('wire').solve(st('wire', { awg: 22, T: 20 }));
  near(hot.extra.Rm / cold.extra.Rm, 1 + 0.00393 * 80, 0.01);
});
const WM = await vite.ssrLoadModule('/src/calc/adv/wire/model.ts');
test('wire ampacity from the heat balance against NEC Table 310.17 (single conductor in free air, 30 C): 12 AWG 30 / 35 / 40 A at 60 / 75 / 90 C, 14 AWG 90 C 35 A, 10 AWG 90 C 55 A, within 8 %', () => {
  const amp = (awg, rating) => WM.wAmp(WM.wGeom({ cond: 'solid', size: 'awg', awg }), { ins: 'pvc70', wall: 0.5e-3, Ta: 30, emis: 0.9 }, rating);
  for (const [awg, rating, nec] of [[12, 60, 30], [12, 75, 35], [12, 90, 40], [14, 90, 35], [10, 90, 55]]) near(amp(awg, rating), nec, 8, `${awg} AWG at ${rating} C`);
  // the ampacity follows the insulation class, the wall and the ambient
  const base = amp(12, 90);
  assert.ok(WM.wAmp(WM.wGeom({ cond: 'solid', size: 'awg', awg: 12 }), { ins: 'sil', wall: 0.5e-3, Ta: 30, emis: 0.9 }, 180) > 1.5 * base, 'silicone at 180 C carries far more than PVC');
  assert.ok(WM.wAmp(WM.wGeom({ cond: 'solid', size: 'awg', awg: 12 }), { ins: 'pvc70', wall: 0.5e-3, Ta: 50, emis: 0.9 }, 90) < base, 'a hot ambient lowers it');
  // the calculator warns above the ampacity and shows it
  const hi = byId('wire').solve(st('wire', { awg: 22, I: 30 }));
  assert.ok(hi.warnings.some(w => /ampacity/.test(w)), hi.warnings.join('|'));
  const lo = byId('wire').solve(st('wire', { awg: 22, I: 1 }));
  assert.ok(!lo.warnings.some(w => /ampacity/.test(w)));
  near(out(lo, 'Ampacity').value, W.ampacity(22, 'pvc105', 0.4e-3, 25), 1e-9);
});
test('fusing: Onderdonk 30 AWG (100.5 cmil) 1 s is 14.7 A, time scales 1/I^2, Preece 10.3 A, solve both ways', () => {
  const A = W.awgAreaMm2(30), cmil = 10.03 * 10.03;
  const hand = cmil * Math.sqrt(Math.log10(1 + (1083 - 25) / (234 + 25)) / (33 * 1));
  near(hand, 14.7, 1);
  near(W.onderdonkI(A, 1, 25), hand, 0.5);
  near(W.onderdonkT(A, W.onderdonkI(A, 0.37, 25), 25), 0.37, 0.001);
  near(W.onderdonkT(A, 2 * hand, 25), 0.25, 0.5);
  near(W.preeceI(A), 10244 * Math.pow(0.01003, 1.5), 0.5); near(W.preeceI(A), 10.3, 1.5);
  const r = byId('wire').solve(st('wire', { awg: 30, If: 14.7 }, {}, 'tf'));
  near(r.v.tf, 1, 2);
  const q = byId('wire').solve(st('wire', { awg: 30, tf: 1 }, {}, 'If'));
  near(q.v.If, 14.7, 1);
  assert.ok(byId('wire').solve(st('wire', { awg: 30, tf: 0.001 }, {}, 'If')).warnings.some(w => /5 ms/.test(w)));
});

/* ------------------------------------------------------------------------------------------------ db */
test('dB: 0 dBm into 50 ohm is 223.6 mV rms, 0.632 Vpp, 1 mW, -30 dBW; 0 dBV is +2.2 dBu; +4 dBu is 1.228 V', () => {
  const lv = (unit, x, z = 50) => D.toVrms(unit, x, z);
  near(lv('dBm', 0), Math.sqrt(0.05), 0.001); near(lv('dBm', 0), 0.2236, 0.05);
  const r = byId('db').solve(st('db', { x: 0, z: 50 }, { unit: 'dBm' }));
  near(out(r, 'V peak to peak').value, 0.6325, 0.05); near(out(r, 'W').value, 1e-3, 0.001);
  assert.ok(Math.abs(out(r, 'dBW').value + 30) < 1e-9);
  const g = byId('db').solve(st('db', { x: 0 }, { unit: 'dBV' }));
  assert.ok(Math.abs(out(g, 'dBu').value - 2.2185) < 0.001, out(g, 'dBu').text);
  near(lv('dBu', 0), 0.7746, 0.01); near(lv('dBu', 4), 1.228, 0.1);
  near(lv('dBm', 0, 600), 0.7746, 0.01, '0 dBm into 600 ohm is 0 dBu');
  near(lv('Vpp', 2), 0.7071, 0.01); near(lv('Vpk', 1), 0.7071, 0.01);
  near(lv('dBuV', 120), 1, 0.001);
});
test('dB: every unit converts through every other and back', () => {
  const units = ['dBm', 'dBW', 'dBV', 'dBu', 'dBuV', 'Vrms', 'Vpk', 'Vpp', 'W'];
  for (const u of units) {
    const r = byId('db').solve(st('db', { x: u === 'W' || u.startsWith('V') ? 0.37 : -13.2, z: 75 }, { unit: u }));
    const key = { dBm: 'dBm', dBW: 'dBW', dBV: 'dBV', dBu: 'dBu', dBuV: 'dBµV', Vrms: 'V rms', Vpk: 'V peak', Vpp: 'V peak to peak', W: 'W' };
    for (const v of units.filter(x => x !== u)) {
      const o = r.outputs.find(q => q.label === key[v]);
      const back = byId('db').solve(st('db', { x: o.value, z: 75 }, { unit: v }));
      near(out(back, key[u]).value, st('db', { x: u === 'W' || u.startsWith('V') ? 0.37 : -13.2 }).v.x, 1e-6, `${u} via ${v}`);
    }
  }
});
test('dB: ratios both ways (2 is 6.02 dB voltage, 3.01 dB power, 10 is 20 dB), SI prefixes', () => {
  const v = byId('db').solve(st('db', { ratio: 2 }, { tab: 'ratio', rkind: 'voltage' }));
  near(out(v, 'Voltage ratio in dB').value, 6.0206, 0.001);
  near(byId('db').solve(st('db', { ratio: 2 }, { tab: 'ratio', rkind: 'power' })).v.db, 3.0103, 0.001);
  near(byId('db').solve(st('db', { ratio: 10 }, { tab: 'ratio', rkind: 'voltage' })).v.db, 20, 0.001);
  near(byId('db').solve(st('db', { db: -3 }, { tab: 'ratio', rkind: 'power' }, 'ratio')).v.ratio, 0.5012, 0.01);
  near(byId('db').solve(st('db', { db: 40 }, { tab: 'ratio', rkind: 'voltage' }, 'ratio')).v.ratio, 100, 0.001);
  const p = byId('db').solve(st('db', { pv: 4700 }, { tab: 'prefix' }));
  assert.equal(out(p, 'Engineering form').text, '4.7 k');
  assert.equal(byId('db').solve(st('db', { pv: 2.2e-9 }, { tab: 'prefix' })).outputs[0].text, '2.2 n');
});

/* ------------------------------------------------------------------------------------------------ actions on the circuit */
const empty = () => ({ parts: [], wires: [], labels: [], probes: [], graphics: [] });
function applyAll(doc, ops) { let d = doc; for (const o of ops) d = applyOp(d, o).doc; return d; }
/** 12 V source, a long wire (selected), a load: the circuit the series actions are proved on */
function baseDoc(rload, wire = [4, 4, 20, 4]) {
  const ops = [
    { op: 'add', part: { type: 'vdc', id: 'V1', pins: [[4, 4], [4, 8]], p: { v: 12 } } },
    { op: 'add', part: { type: 'res', id: 'RL', pins: [[20, 4], [20, 8]], p: { r: rload } } },
    { op: 'add', part: { type: 'gnd', id: 'GND1', pins: [[12, 10]] } },
    { op: 'wire', a: [4, 8], b: [4, 10] }, { op: 'wire', a: [4, 10], b: [12, 10] }, { op: 'wire', a: [12, 10], b: [20, 10] }, { op: 'wire', a: [20, 8], b: [20, 10] },
    { op: 'wire', a: [wire[0], wire[1]], b: [wire[2], wire[3]] },
    { op: 'label', name: 'SRC', at: [4, 4] }, { op: 'label', name: 'LOAD', at: [20, 4] },
    { op: 'probe', probe: { label: 'V load', kind: 'v', at: [20, 4] } },
  ];
  return applyAll({ bsc: 1, name: 'calc action proof', ...empty() }, ops);
}
const ctxFor = (wire, extra = []) => ({ selection: [{ id: `w:${wire.join(',')}`, type: 'wire', p: {} }, ...extra], placeAt: [30, 4], measured: {} });
function save(name, doc) { const f = `${TMP}/${name}.bsc`; fs.writeFileSync(f, JSON.stringify(doc)); return f; }
function drawing(name, doc) {
  const f = save(name, doc), cp = `${TMP}/${name}.check.bsc`; fs.copyFileSync(f, cp);
  return JSON.parse(run(['app', '--file', cp, 'check-drawing'], 60000));
}
function opv(file) { const j = JSON.parse(run(['op', file])); return Object.fromEntries(j.net_names.map((n, i) => [n, j.node_v[i]])); }
const act = (id, aid) => byId(id).actions.find(a => a.id === aid);

test('trace action: R_TRACE in series with the wire: check-drawing clean, the simulated drop equals I x R of the calculator', { skip: noExe }, () => {
  const wire = [4, 4, 20, 4];
  const base = baseDoc(4);
  const s = st('trace', { I: 3, dT: 10, L: 0.1, Ta: 25 }), r = byId('trace').solve(s);
  const ctx = ctxFor(wire);
  assert.ok(act('trace', 'add-trace').when(s, ctx));
  const ops = act('trace', 'add-trace').ops(s, r, ctx);
  const doc = applyAll(base, ops);
  const rt = doc.parts.find(p => p.id === 'R_TRACE'); assert.ok(rt); near(rt.p.r, r.extra.R, 0.001);
  const f = save('trace-series', doc);
  const dr = drawing('trace-series', doc);
  assert.equal(dr.faults, 0, JSON.stringify(dr.findings));
  // simulated: V(SRC) - V(LOAD) = I R, I = 12 / (4 + R)
  const v = opv(f);
  const R = r.extra.R, I = 12 / (4 + R);
  near(v.SRC - v.LOAD, I * R, 0.5, 'drop');
  near(v.LOAD, 12 * 4 / (4 + R), 0.01);
  console.log(`# trace: R_TRACE ${(R * 1e3).toFixed(2)} mOhm, drop simulated ${((v.SRC - v.LOAD) * 1e3).toFixed(3)} mV, calculated ${(I * R * 1e3).toFixed(3)} mV`);
  // the note
  const note = act('trace', 'note-trace').ops(s, r, ctx);
  const nd = applyAll(doc, note); assert.equal(nd.graphics.length, doc.graphics.length + 1);
  { const dn = drawing('trace-note', nd); assert.equal(dn.faults, 0, JSON.stringify(dn.findings)); }
  // a vertical wire works too
  const vw = [4, 4, 4, 12], vd = baseDoc(4, vw);
  void vd;
});
test('trace action: a wire shorter than the resistor is not offered, a slanted one neither', () => {
  const s = st('trace'), a = act('trace', 'add-trace');
  assert.equal(a.when(s, ctxFor([4, 4, 7, 4])), false);
  assert.equal(a.when(s, ctxFor([4, 4, 10, 9])), false);
  assert.equal(a.when(s, { selection: [], placeAt: [0, 0] }), false);
  assert.equal(a.when(s, ctxFor([4, 4, 12, 4])), true);
});
test('trace action on a vertical wire: drawing clean, drop equal', { skip: noExe }, () => {
  // rotate the proof: source on the left, long vertical wire from the source + up to a horizontal run
  const ops = [
    { op: 'add', part: { type: 'vdc', id: 'V1', pins: [[4, 16], [4, 20]], p: { v: 12 } } },
    { op: 'add', part: { type: 'res', id: 'RL', pins: [[16, 4], [20, 4]], p: { r: 6 } } },
    { op: 'add', part: { type: 'gnd', id: 'GND1', pins: [[20, 22]] } },
    { op: 'wire', a: [4, 20], b: [4, 22] }, { op: 'wire', a: [4, 22], b: [20, 22] }, { op: 'wire', a: [20, 4], b: [20, 22] },
    { op: 'wire', a: [4, 16], b: [4, 4] }, { op: 'wire', a: [4, 4], b: [16, 4] },
    { op: 'label', name: 'SRC', at: [4, 16] }, { op: 'label', name: 'LOAD', at: [16, 4] },
  ];
  const base = applyAll({ bsc: 1, name: 'v', ...empty() }, ops);
  const w = [4, 4, 4, 16], s = st('trace', { I: 2, dT: 20, L: 0.2 }), r = byId('trace').solve(s);
  const doc = applyAll(base, act('trace', 'add-trace').ops(s, r, ctxFor(w)));
  const dr = drawing('trace-vertical', doc); assert.equal(dr.faults, 0, JSON.stringify(dr.findings));
  const v = opv(`${TMP}/trace-vertical.bsc`), R = r.extra.R, I = 12 / (6 + R);
  near(v.SRC - v.LOAD, I * R, 1);
});

test('via action: R_VIA and L_VIA in series: drawing clean, DC drop equals I x R (the inductor is a short at DC)', { skip: noExe }, () => {
  const wire = [4, 4, 20, 4], base = baseDoc(4);
  const s = st('via', { I: 3, n: 1 }), r = byId('via').solve(s), ctx = ctxFor(wire);
  assert.ok(act('via', 'add-via').when(s, ctx));
  const doc = applyAll(base, act('via', 'add-via').ops(s, r, ctx));
  near(doc.parts.find(p => p.id === 'R_VIA').p.r, r.extra.Rn, 0.001); near(doc.parts.find(p => p.id === 'L_VIA').p.l, r.extra.Ln, 0.001);
  const dr = drawing('via-series', doc); assert.equal(dr.faults, 0, JSON.stringify(dr.findings));
  const v = opv(`${TMP}/via-series.bsc`), R = r.extra.Rn, I = 12 / (4 + R);
  near(v.SRC - v.LOAD, I * R, 1, 'drop');
  console.log(`# via: R ${(R * 1e3).toFixed(3)} mOhm L ${(r.extra.Ln * 1e9).toFixed(3)} nH, simulated drop ${((v.SRC - v.LOAD) * 1e3).toFixed(3)} mV, calculated ${(I * R * 1e3).toFixed(3)} mV`);
  assert.equal(act('via', 'add-via').when(s, ctxFor([4, 4, 10, 4])), false, 'needs 8 grid units');
});

test('wire action: R_WIRE in series: drawing clean, simulated drop equals the calculator drop', { skip: noExe }, () => {
  const wire = [4, 4, 20, 4], base = baseDoc(4);
  const s = st('wire', { awg: 22, L: 3, T: 20, I: 3 }), r = byId('wire').solve(s), ctx = ctxFor(wire);
  const doc = applyAll(base, act('wire', 'add-wire').ops(s, r, ctx));
  const dr = drawing('wire-series', doc); assert.equal(dr.faults, 0, JSON.stringify(dr.findings));
  const v = opv(`${TMP}/wire-series.bsc`), R = r.extra.R, I = 12 / (4 + R);
  near(v.SRC - v.LOAD, I * R, 0.5);
  console.log(`# wire: 3 m AWG 22 = ${R.toFixed(4)} Ohm, simulated drop ${(v.SRC - v.LOAD).toFixed(4)} V, calculated ${(I * R).toFixed(4)} V`);
});

/** a CSV of a tran run: time and a column by name */
function tran(file, stop, maxStep) {
  const o = `${TMP}/${path.basename(file, '.bsc')}.csv`;
  run(['tran', file, '--stop', String(stop), '--max-step', String(maxStep), '--out', o], 120000);
  const lines = fs.readFileSync(o, 'utf8').trim().split(/\r?\n/), split = l => l.match(/"[^"]*"|[^,]+/g).map(x => x.replace(/"/g, '')), head = split(lines[0]);
  const rows = lines.slice(1).map(l => split(l).map(Number));
  return { head, col: n => { const i = head.findIndex(h => h.toLowerCase().includes(n.toLowerCase())); assert.ok(i >= 0, `${n} in ${head}`); return rows.map(r => r[i]); }, t: rows.map(r => r[0]) };
}
const cross = (t, y, level) => { for (let i = 1; i < t.length; i++) if (y[i - 1] < level && y[i] >= level) return t[i - 1] + (level - y[i - 1]) / (y[i] - y[i - 1]) * (t[i] - t[i - 1]); return NaN; };

test('impedance action: the line test circuit is drawn clean and the pulse arrives after the calculated delay at half amplitude', { skip: noExe }, () => {
  const s = st('impedance', { h: 1.6e-3, er: 4.5, w: 3e-3, len: 0.3 }, { type: 'micro' }), r = byId('impedance').solve(s);
  const ops = act('impedance', 'place-line').ops(s, r, { selection: [], placeAt: [4, 4] });
  const doc = applyAll({ bsc: 1, name: 'line test', ...empty() }, ops);
  const dr = drawing('imp-line-test', doc); assert.equal(dr.faults, 0, JSON.stringify(dr.findings));
  const td = r.extra.tpd * 0.3;
  const tr = tran(`${TMP}/imp-line-test.bsc`, 8 * td, td / 50);
  const vin = tr.col('V(IN)'), vout = tr.col('V(OUT)');
  const fin = Math.max(...vout);
  near(fin, 0.5, 2, 'matched load: half the source');
  const d = cross(tr.t, vout, 0.25) - cross(tr.t, vin, 0.25);
  near(d, td, 3, 'delay');
  console.log(`# impedance line test: Z0 ${r.extra.z0.toFixed(2)} Ohm, td calculated ${(td * 1e9).toFixed(3)} ns, simulated ${(d * 1e9).toFixed(3)} ns, V out ${fin.toFixed(3)} V`);
});
test('impedance action: the line in series with a wire and apply to a selected tline part', { skip: noExe }, () => {
  const wire = [4, 4, 20, 4], base = baseDoc(50);
  const s = st('impedance', { h: 1.6e-3, er: 4.5, w: 3e-3, len: 0.3 }, { type: 'micro' }), r = byId('impedance').solve(s), ctx = ctxFor(wire);
  assert.ok(act('impedance', 'series-line').when(s, ctx));
  assert.equal(act('impedance', 'series-line').when(s, ctxFor([4, 4, 8, 4])), false);
  const doc = applyAll(base, act('impedance', 'series-line').ops(s, r, ctx));
  const dr = drawing('imp-series', doc); assert.equal(dr.faults, 0, JSON.stringify(dr.findings));
  const tl = doc.parts.find(p => p.type === 'tline'); near(tl.p.z0, r.extra.z0, 0.001); near(tl.p.td, r.extra.tpd * 0.3, 0.001);
  // DC: a line is a wire, the load sees the full source
  near(opv(`${TMP}/imp-series.bsc`).LOAD, 12, 0.5);
  // apply to a selected line: z0 and td change, variant ideal
  const ctx2 = { selection: [{ id: 'TL1', type: 'tline', p: tl.p }], placeAt: [0, 0] };
  assert.ok(act('impedance', 'apply-line').when(s, ctx2)); assert.ok(!act('impedance', 'apply-line').when(s, ctx));
  const s2 = st('impedance', { h: 0.2e-3, er: 4.2, w: 0.15e-3, len: 0.05 }, { type: 'strip' }), r2 = byId('impedance').solve(s2);
  const d2 = applyAll(doc, act('impedance', 'apply-line').ops(s2, r2, ctx2));
  const t2 = d2.parts.find(p => p.id === 'TL1'); near(t2.p.z0, r2.extra.z0, 0.001); near(t2.p.td, r2.extra.tpd * 0.05, 0.001); assert.equal(t2.variant, 'ideal');
});
