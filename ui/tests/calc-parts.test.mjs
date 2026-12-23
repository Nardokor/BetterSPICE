// The Parts calculators (LED resistor, 555, op-amp gain, buck and boost, crystal load capacitors, heatsink) against
// outside references, and every circuit they place: drawn with 0 faults (bspice app check-drawing) and simulated
// (bspice tran / ac / op), the simulated value matching the calculator.
// References: NE555 datasheet (TI SLFS022) equations, TI SLVA477 (buck power stage) and SLVA372 (boost), crystal
// makers' application notes for CL, textbook op-amp gain, LED resistor law of every LED datasheet.
// Run: node --test ui/tests/calc-parts.test.mjs
// The simulator is bspice.exe: BSPICE=<path>, else the tree's own target/release (an installed older copy fails the newer checks). The LED proof needs an
// engine with the LED `vf` at `if_test` parameters (0.7.0 and newer): with an older bspice it is skipped.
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
const { CALCS } = types;
const calc = id => CALCS.find(c => c.id === id);
const buckMod = await vite.ssrLoadModule('/src/calc/defs/buck.ts');
const t555 = await vite.ssrLoadModule('/src/calc/defs/timer555.ts');
const oaMod = await vite.ssrLoadModule('/src/calc/defs/opamp.ts');
const xtal = await vite.ssrLoadModule('/src/calc/defs/crystal.ts');
const therm = await vite.ssrLoadModule('/src/calc/defs/thermal.ts');

/* ---------- the simulator ---------- */
const exeCandidates = [process.env.BSPICE, path.join(here, '..', '..', 'target', 'release', 'bspice.exe'), path.join(here, '..', '..', 'target', 'release', 'bspice')].filter(Boolean);
// the first one that has the drawing check (an old build has no `app --file`)
const EXE = exeCandidates.find(p => { try { return fs.existsSync(p) && /check-drawing/.test(execFileSync(p, ['app', 'help'], { env: { ...process.env, BSPICE_PORT: '1' }, encoding: 'utf8', timeout: 20000, stdio: ['ignore', 'pipe', 'pipe'] })); } catch { return false; } });
const work = fs.mkdtempSync(path.join(process.env.CALC_TEST_TMP || (fs.existsSync('D:/BetterSPICE-temp') ? 'D:/BetterSPICE-temp' : os.tmpdir()), 'calc-parts-'));
after(() => fs.rmSync(work, { recursive: true, force: true }));
const run = args => { try { return execFileSync(EXE, args, { env: { ...process.env, BSPICE_PORT: '1' }, encoding: 'utf8', timeout: 170000, stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1 << 28 }); } catch (e) { return (e.stdout || '') + (e.stderr || ''); } };
const json = txt => JSON.parse(txt.slice(txt.indexOf('{\n')));
const sim = { skip: EXE ? false : 'no bspice built from this tree (set BSPICE, or cargo build --release -p bs-cli)' };

/* ---------- helpers ---------- */
function state(def, over = {}, choices = {}, solve) {
  const v = {}; for (const f of def.fields) v[f.key] = f.value; Object.assign(v, over);
  const c = {}; for (const ch of def.choices || []) c[ch.key] = ch.value; Object.assign(c, choices);
  return { v, c, solve };
}
function placed(id, over, choices, solve, action = 'place', selection = [], placeAt = [10, 10]) {
  const def = calc(id), s = state(def, over, choices, solve), r = def.solve(s);
  const ctx = { selection, placeAt }, a = def.actions.find(x => x.id === action);
  const ops = a.ops(s, r, ctx);
  let doc = docops.emptyDoc(`${id} ${action}`);
  if (action !== 'apply') for (const o of ops) doc = docops.applyOp(doc, o).doc;
  const open = typeof a.open === 'function' ? a.open(s, r, ctx) : a.open;
  return { def, s, r, ops, doc, open };
}
const save = (doc, name) => { const p = path.join(work, name + '.bsc'); fs.writeFileSync(p, JSON.stringify(doc)); return p; };
function drawing(doc, name) {
  const p = save(doc, name), copy = p.replace(/\.bsc$/, '.check.bsc');
  fs.copyFileSync(p, copy);
  return JSON.parse(run(['app', '--file', copy, 'check-drawing']));
}
const tran = (p, stop, step) => json(run(['tran', p, '--stop', String(stop), '--max-step', String(step), '--out', 'json']));
const ser = (o, n) => o.series.find(s => s.name === n).values;
const serDb = (o, n) => o.series.find(s => s.name === n).mag_db;
const within = (o, from, to) => { const idx = []; for (let i = 0; i < o.t.length; i++) if (o.t[i] >= from && (to === undefined || o.t[i] <= to)) idx.push(i); return idx; };
const pp = a => Math.max(...a) - Math.min(...a);
const mean = a => a.reduce((x, y) => x + y, 0) / a.length;
function freqDuty(o, vals, from) {
  const t = o.t, idx = within(o, from), lo = Math.min(...idx.map(i => vals[i])), hi = Math.max(...idx.map(i => vals[i])), mid = (lo + hi) / 2, rises = [], falls = [];
  for (let k = 1; k < t.length; k++) { if (t[k] < from) continue; const a = vals[k - 1] - mid, b = vals[k] - mid, x = t[k - 1] + (t[k] - t[k - 1]) * (-a) / (b - a); if (a < 0 && b >= 0) rises.push(x); else if (a >= 0 && b < 0) falls.push(x); }
  const T = (rises[rises.length - 1] - rises[0]) / (rises.length - 1);
  let hs = 0, n = 0; for (const f of falls) { const r = rises.filter(x => x < f).pop(); if (r !== undefined) { hs += f - r; n++; } }
  return { f: 1 / T, duty: hs / n / T * 100 };
}
const near = (a, b, rel, msg) => assert.ok(Math.abs(a / b - 1) <= rel, `${msg ?? ''} ${a} vs ${b} (${(Math.abs(a / b - 1) * 100).toFixed(2)} % off, allowed ${rel * 100} %)`);
const out = (r, label) => r.outputs.find(o => o.label === label);

/* ---------- every calculator: fields, text rules ---------- */
const mine = ['led', 'timer555', 'opamp', 'buck', 'crystal', 'thermal'];
test('the six parts calculators are registered with the contract fields', () => {
  for (const id of mine) {
    const d = calc(id);
    assert.ok(d, id);
    assert.equal(d.group, 'Parts');
    assert.ok(d.icon.length > 20 && d.blurb && d.keywords.length >= 5 && d.source && d.related?.length, id);
    assert.ok(d.formulas({ v: {}, c: {} }).items.length >= 3, id);
  }
});
test('UI text has no em dashes, semicolons or exclamation marks', () => {
  const bad = /[\u2014;!]/;
  const texts = [];
  for (const id of mine) {
    const d = calc(id);
    texts.push(d.title, d.blurb, d.source);
    for (const f of d.fields) texts.push(f.label, f.note ?? '');
    for (const c of d.choices ?? []) texts.push(c.label, ...c.options.map(o => o.label));
    for (const a of d.actions ?? []) texts.push(typeof a.label === 'string' ? a.label : a.label({ v: {}, c: {} }, { selection: [], placeAt: [0, 0] }));
    for (const choice of [{}, { tab: 'monostable' }, { tab: 'noninverting' }, { tab: 'difference' }, { tab: 'summing' }, { tab: 'boost' }]) {
      const s = state(d, {}, choice);
      const r = d.solve(s);
      texts.push(...r.outputs.map(o => o.label + (o.text ?? '')), ...(r.warnings ?? []));
      for (const it of d.formulas(s).items) texts.push(...Object.values(it));
      for (const v of d.visuals?.(s, r) ?? []) texts.push(v.title ?? '', ...(v.markers ?? []).map(m => m.label));
    }
  }
  // the warnings of stressed states
  for (const [id, over, ch] of [['led', { vs: 3, count: 3 }, {}], ['led', { vs: 24, i: 0.03 }, {}], ['timer555', { ra: 100 }, {}], ['timer555', { rb: 1e3, ra: 1e3 }, {}], ['buck', { l: 1e-7, iout: 0.1 }, {}], ['crystal', { cstray: 20e-12 }, {}], ['thermal', { p: 40 }, {}], ['opamp', { r1: 100, rf: 5e6, gbw: 1e4 }, {}]]) {
    const d = calc(id); texts.push(...d.solve(state(d, over, ch)).warnings);
  }
  for (const t of texts) assert.ok(!bad.test(String(t)), `"${t}"`);
});

/* ---------- 1. LED resistor ---------- */
test('LED: R = (Vs - Vf) / I, the textbook case 5 V, 2 V LED, 20 mA is 150 ohm', () => {
  const r = calc('led').solve(state(calc('led'), { vs: 5, vf: 2, ift: 0.02, i: 0.02, count: 1 }));
  near(out(r, 'Exact value').value, 150, 1e-9);
  assert.equal(out(r, 'Standard value').value, 150);
});
test('LED: a string, the nearest E12 / E24 values and the power', () => {
  const d = calc('led');
  // 12 V, three 2 V LEDs at 20 mA: (12 - 6) / 0.02 = 300, E24 300, E12 330
  let r = d.solve(state(d, { vs: 12, vf: 2, i: 0.02, count: 3 }));
  near(out(r, 'Exact value').value, 300, 1e-9);
  assert.equal(out(r, 'Standard value').value, 300);
  r = d.solve(state(d, { vs: 12, vf: 2, i: 0.02, count: 3 }, { series: 'E12' }));
  assert.equal(out(r, 'Standard value').value, 330);
  near(out(r, 'Current with it').value, 0.01818, 0.01);
  near(out(r, 'Resistor power').value, 0.0182 ** 2 * 330, 0.02);
  // a resistor of 1 ohm at 24 V is far above a quarter watt
  r = d.solve(state(d, { vs: 24, vf: 2, i: 0.03, count: 1 }));
  assert.ok(r.warnings.some(w => /quarter-watt/.test(w)));
});
test('LED: the supply cannot drive the string; solving the current from a given resistor', () => {
  const d = calc('led');
  assert.ok(d.solve(state(d, { vs: 3, vf: 2, count: 2 })).warnings.some(w => /below the string voltage/.test(w)));
  const r = d.solve(state(d, { vs: 5, vf: 2, ift: 0.02, r: 150 }, {}, 'i'));
  near(out(r, 'LED current').value, 0.02, 0.01);
});
test('LED: place, draw with 0 faults and simulate within 2 % (engine LED from vf at if_test)', { ...sim }, () => {
  for (const [name, over, ch] of [['led1', { vs: 5, i: 0.01 }, {}], ['led3', { vs: 12, i: 0.015, vf: 2.1, count: 3 }, { color: 'green' }], ['led-blue', { vs: 9, i: 0.02, vf: 3.2, ift: 0.02, count: 2 }, { color: 'blue', series: 'E96' }]]) {
    const { r, doc, open } = placed('led', over, ch);
    const c = drawing(doc, name);
    assert.equal(c.faults, 0, JSON.stringify(c.lines)); assert.equal(c.todo, 0, JSON.stringify(c.lines));
    assert.ok(open.live);
    const op = json(run(['op', save(doc, name)]));
    const i = Math.abs(op.pin_i[op.part_ids.indexOf('D_LED1')][0]);
    near(i, r.extra.iAct, 0.02, name);
  }
});
test('LED: apply sets the selected resistor', () => {
  const { ops } = placed('led', {}, {}, undefined, 'apply', [{ id: 'R7', type: 'res', p: { r: 1 } }, { id: 'C1', type: 'cap', p: {} }]);
  assert.deepEqual(ops.map(o => [o.op, o.id, o.key]), [['set', 'R7', 'r']]);
});

/* ---------- 2. 555 ---------- */
test('555: NE555 datasheet equations f = 1.44 / ((RA + 2 RB) C), t = 1.1 R C', () => {
  const d = calc('timer555');
  let r = d.solve(state(d, { ra: 1e3, rb: 10e3, c: 100e-9 }));
  near(out(r, 'Frequency').value, 1.44 / ((1e3 + 20e3) * 100e-9), 0.005);   // the 0.693 form of the same law agrees within 0.2 %
  near(out(r, 'Duty cycle').value, 11 / 21 * 100, 1e-9);
  near(out(r, 'Output high time').value, 0.693 * 11e3 * 100e-9, 0.002);
  near(out(r, 'Output low time').value, 0.693 * 10e3 * 100e-9, 0.002);
  r = d.solve(state(d, { rm: 10e3, c: 100e-9 }, { tab: 'monostable' }));
  near(out(r, 'Pulse width').value, 1.1e-3, 1e-9);
});
test('555: the diode across RB gives a duty under 50 % and a warning without it', () => {
  const d = calc('timer555');
  let r = d.solve(state(d, { ra: 1e3, rb: 10e3, c: 100e-9, vd: 0 }, { diode: 'diode' }));
  near(out(r, 'Duty cycle').value, 1 / 11 * 100, 1e-9);
  near(out(r, 'Output high time').value, 0.693 * 1e3 * 100e-9, 0.002);
  r = d.solve(state(d, { f: 1000, duty: 30, c: 100e-9 }, {}, 'ra'));
  assert.ok(r.warnings.some(w => /diode/.test(w)));
  r = d.solve(state(d, { f: 1000, duty: 30, c: 100e-9 }, { diode: 'diode' }, 'ra'));
  assert.ok(!r.warnings.some(w => /without the diode/.test(w)));
  near(out(r, 'Frequency').value, 1000, 1e-9);
  near(out(r, 'Duty cycle').value, 30, 1e-9);
});
test('555: solving RA and RB for a frequency and duty gives it back', () => {
  const d = calc('timer555');
  for (const [f, duty, diode] of [[1000, 60, 'plain'], [440, 75, 'plain'], [2000, 20, 'diode'], [50, 50, 'diode']]) {
    const s = state(d, { f, duty, c: 100e-9 }, { diode }, 'ra'), r = d.solve(s);
    const q = t555.astable(r.v.ra, r.v.rb, 100e-9, diode === 'diode', r.v.vcc, diode === 'diode' ? r.v.vd : 0);
    near(q.f, f, 1e-9); near(q.duty * 100, duty, 1e-9);
  }
});
test('555: place astable (plain and diode) and monostable, 0 faults, simulated frequency within 5 %', { ...sim }, () => {
  for (const [name, over, ch] of [['a555', { ra: 1e3, rb: 10e3, c: 100e-9 }, {}], ['a555d', { ra: 1e3, rb: 9e3, c: 100e-9 }, { diode: 'diode' }], ['m555', { rm: 10e3, c: 100e-9 }, { tab: 'monostable' }]]) {
    const { r, doc, open } = placed('timer555', over, ch);
    const c = drawing(doc, name);
    assert.equal(c.faults, 0, JSON.stringify(c.lines)); assert.equal(c.todo, 0, JSON.stringify(c.lines));
    assert.equal(open.analysis.kind, 'tran');
    const o = tran(save(doc, name), open.analysis.args.stop, open.analysis.args.maxStep);
    const fd = freqDuty(o, ser(o, 'V(OUT)'), open.measurements[0].args.from);
    const fm = open.measurements.find(m => m.kind === 'freq'), dm = open.measurements.find(m => m.kind === 'duty');
    if (name === 'm555') {
      near(fd.f, 1 / (r.extra.t * 5), 0.05, name);
      near(fd.duty, 20, 0.12, name);   // pulse width / period
    } else {
      near(fd.f, r.extra.f, 0.05, name);
      assert.ok(fd.f >= fm.min && fd.f <= fm.max, `${name} freq ${fd.f} not in [${fm.min}, ${fm.max}]`);
      assert.ok(Math.abs(fd.duty - r.extra.duty * 100) < 3, `${name} duty ${fd.duty} vs ${r.extra.duty * 100}`);
      assert.ok(fd.duty >= dm.min - 0.5 && fd.duty <= dm.max + 0.5);
    }
  }
});

/* ---------- 3. op-amp ---------- */
test('op-amp: ideal gains of the four stages and the bandwidth GBW / noise gain', () => {
  const d = calc('opamp');
  const g = (tab, over) => d.solve(state(d, over, { tab }));
  near(out(g('inverting', { r1: 10e3, rf: 100e3 }), 'Gain').value, -10, 1e-9);
  near(out(g('noninverting', { r1: 10e3, rf: 90e3 }), 'Gain').value, 10, 1e-9);
  near(out(g('difference', { r1: 10e3, rf: 47e3 }), 'Gain').value, 4.7, 1e-9);
  const sm = g('summing', { r1: 10e3, r2: 20e3, rf: 100e3 });
  near(sm.outputs.find(o => o.label === 'Gain').value, -10, 1e-9);
  near(sm.outputs.find(o => o.label === 'Gain from input 2').value, -5, 1e-9);
  near(out(g('inverting', { r1: 10e3, rf: 100e3, gbw: 1e6 }), 'Bandwidth (-3 dB)').value, 1e6 / 11, 1e-9);
  near(out(g('noninverting', { r1: 10e3, rf: 90e3, gbw: 1e6 }), 'Bandwidth (-3 dB)').value, 1e5, 1e-9);
  near(out(g('summing', { r1: 10e3, r2: 10e3, rf: 100e3, gbw: 1e6 }), 'Bandwidth (-3 dB)').value, 1e6 / 21, 1e-9);
  // the closed-loop response at fc is 3 dB down
  const h = oaMod.closedLoop(-10, 11, 1e5, 1e6, 1e6 / 11);
  near(Math.hypot(...h), 10 / Math.SQRT2, 2e-4);
});
test('op-amp: resistor pairs for a target gain from E24', () => {
  const d = calc('opamp');
  const r = d.solve(state(d, { gain: 4.7, r1: 10e3 }, { tab: 'inverting', series: 'E24' }, 'rf'));
  assert.equal(out(r, 'Rf nearest E24').value, 47e3);
  const pairs = oaMod.bestPairs(2.5, 'noninverting', 'E24');
  assert.ok(pairs.length >= 5 && Math.abs(pairs[0].err) < 0.01, JSON.stringify(pairs[0]));   // 1.5 on 1 (gain 2.5) is exact
  const p2 = oaMod.bestPairs(7.3, 'inverting', 'E96');
  assert.ok(Math.abs(p2[0].err) < 0.5);
});
test('op-amp: place the four stages, 0 faults, AC gain within 1 % and bandwidth within 10 %', { ...sim }, () => {
  for (const [tab, over] of [['inverting', { r1: 10e3, rf: 100e3, gbw: 1e6 }], ['noninverting', { r1: 10e3, rf: 90e3, gbw: 2e6 }], ['difference', { r1: 10e3, rf: 47e3, gbw: 1e6 }], ['summing', { r1: 10e3, r2: 20e3, rf: 100e3, gbw: 1e6 }]]) {
    const { r, doc, open } = placed('opamp', over, { tab });
    const name = 'oa-' + tab, c = drawing(doc, name);
    assert.equal(c.faults, 0, JSON.stringify(c.lines)); assert.equal(c.todo, 0, JSON.stringify(c.lines));
    const a = open.analysis.args;
    const o = json(run(['ac', save(doc, name), '--source', a.source, '--fstart', String(a.fStart), '--fstop', String(a.fStop), '--ppd', '40', '--out', 'json']));
    const mag = serDb(o, 'V(OUT)'), f = o.f;
    near(Math.pow(10, mag[0] / 20), Math.abs(r.extra.g), 0.01, name);
    const ref = mag[0], k = mag.findIndex(m => m <= ref - 3.0103);
    const fc = f[k - 1] * Math.pow(f[k] / f[k - 1], (mag[k - 1] - (ref - 3.0103)) / (mag[k - 1] - mag[k]));
    near(fc, r.extra.fc, 0.10, name + ' bandwidth');
    assert.ok(open.measurements.some(m => m.kind === 'bw3db') && open.measurements.some(m => m.kind === 'gain'));
  }
});

/* ---------- 4. buck and boost ---------- */
test('buck: TI SLVA477 equations', () => {
  const d = calc('buck');
  // 12 V to 5 V, 2 A, 500 kHz, 30 % ripple (0.6 A): L = Vout (Vin - Vout) / (dIL fs Vin) = 9.72 uH (eq. 5)
  const L = buckMod.inductorFor(false, 12, 5, 500e3, 0.6);
  near(L, 5 * 7 / (0.6 * 500e3 * 12), 1e-12);
  near(L, 9.722e-6, 1e-3);
  const st = buckMod.stage(false, 12, 5, 2, 500e3, 1, 10e-6);
  near(st.d, 5 / 12, 1e-12);                          // eq. 1
  near(st.dil, 7 * (5 / 12) / (500e3 * 10e-6), 1e-12);  // eq. 2 (16)
  near(st.ipk, 2 + st.dil / 2, 1e-12);                // eq. 4 (18)
  near(st.icrit, st.dil / 2, 1e-12);
  // eq. 12: Cout(min) = dIL / (8 fs dV), with no ESR
  near(buckMod.capacitorFor(false, 2, st.d, 500e3, st.dil, st.ipk, 0.02, 0), st.dil / (8 * 500e3 * 0.02), 1e-12);
  // eq. 13: the ESR adds ESR x dIL, so the capacitor has to be larger
  assert.ok(buckMod.capacitorFor(false, 2, st.d, 500e3, st.dil, st.ipk, 0.02, 0.01) > buckMod.capacitorFor(false, 2, st.d, 500e3, st.dil, st.ipk, 0.02, 0));
  const r = d.solve(state(d, {}, {}, 'l'));
  near(out(r, 'Inductance, exact').value, 9.722e-6, 1e-3);
  assert.equal(out(r, 'Inductance, E6').value, 10e-6);   // 0.8.1: power inductors come in E6 steps (was E12)
  near(out(r, 'Duty cycle').value, 41.667, 1e-4);
  assert.equal(out(r, 'Mode at this load').text, 'CCM');
});
test('boost: TI SLVA372 equations, D = 1 - Vin / Vout and the CCM boundary', () => {
  const st = buckMod.stage(true, 5, 12, 1, 500e3, 1, 8.2e-6);
  near(st.d, 1 - 5 / 12, 1e-12);
  near(st.iavg, 1 / (1 - st.d), 1e-12);               // Iin = Iout / (1 - D)
  near(st.dil, 5 * st.d / (500e3 * 8.2e-6), 1e-12);   // dIL = Vin D / (fs L)
  near(st.icrit, (1 - st.d) * st.dil / 2, 1e-12);
  near(buckMod.capacitorFor(true, 1, st.d, 500e3, st.dil, st.ipk, 0.1, 0), 1 * st.d / (500e3 * 0.1), 1e-12);
});
test('buck: ripple past the CCM boundary warns: DCM with a diode, negative inductor current with a synchronous switch', () => {
  const d = calc('buck');
  // 0.8.1: a synchronous stage in forced PWM does not go discontinuous (TI SLVA057 2.2), the placed circuit's I(L)
  // goes negative (ui/tests/calc-adv-power.test.mjs simulates it); only the diode stage reports DCM
  const r = d.solve(state(d, { l: 1e-7, iout: 0.1 }, { rect: 'diode' }));
  assert.equal(out(r, 'Mode at this load').text, 'DCM');
  assert.ok(r.warnings.some(w => /discontinuous/.test(w)));
  const s = d.solve(state(d, { l: 1e-7, iout: 0.1 }));
  assert.equal(out(s, 'Mode at this load').text, 'CCM, I(L) < 0');
  assert.ok(s.warnings.some(w => /goes negative/.test(w)));
  assert.ok(d.solve(state(d, { vin: 5, vout: 12 })).warnings.some(w => /below the input/.test(w)));
});
test('buck and boost: place (sync switch and diode), 0 faults, simulated ripple within 10 % and mean at the target', { ...sim }, () => {
  const cases = [['buck-sync', {}, {}], ['buck-diode', {}, { rect: 'diode' }], ['boost-sync', { vin: 5, vout: 12, iout: 1, dv: 0.1 }, { tab: 'boost' }], ['boost-diode', { vin: 5, vout: 12, iout: 1, dv: 0.1 }, { tab: 'boost', rect: 'diode' }]];
  for (const [name, over, ch] of cases) {
    const { r, doc, open } = placed('buck', over, ch, 'l');
    const c = drawing(doc, name);
    assert.equal(c.faults, 0, JSON.stringify(c.lines)); assert.equal(c.todo, 0, JSON.stringify(c.lines));
    const e = r.extra, o = tran(save(doc, name), open.analysis.args.stop, open.analysis.args.maxStep);
    const from = open.measurements[0].args.from, idx = within(o, from);
    const vo = idx.map(i => ser(o, 'V(OUT)')[i]), il = idx.map(i => ser(o, 'I(L_PS)')[i]);
    near(pp(il), e.dil, 0.10, name + ' inductor ripple');
    near(pp(vo), e.dvAct, 0.10, name + ' output ripple');
    const m = mean(vo), mm = open.measurements.find(x => x.name === 'Output mean');
    assert.ok(m >= mm.min && m <= mm.max, `${name} mean ${m} not in [${mm.min}, ${mm.max}]`);
    near(mean(il), e.iavg, 0.06, name + ' mean inductor current');
  }
});

/* ---------- 5. crystal ---------- */
test('crystal: C1 = C2 = 2 (CL - Cstray), the application-note case CL 18 pF, 3 pF stray is 30 pF', () => {
  near(xtal.loadCapsFor(18e-12, 3e-12), 30e-12, 1e-12);
  near(xtal.loadCapsFor(12.5e-12, 3e-12), 19e-12, 1e-9);
  near(xtal.loadCap(30e-12, 30e-12, 3e-12), 18e-12, 1e-12);
  const d = calc('crystal'), r = d.solve(state(d, { cl: 18e-12, cstray: 3e-12 }));
  near(out(r, 'C1 = C2').value, 30e-12, 1e-9);
  near(out(r, 'Nearest E12').value, 33e-12, 1e-9);
  near(out(r, 'CL with it').value, 19.5e-12, 1e-9);
  const back = d.solve(state(d, { c1: 30e-12, cstray: 3e-12 }, {}, 'cl'));
  near(out(back, 'Load capacitance CL').value, 18e-12, 1e-9);
});
test('crystal: ppm to hertz, pulling and critical transconductance', () => {
  const d = calc('crystal'), r = d.solve(state(d, { freq: 16e6, ppm: 20 }));
  near(r.extra.df, 320, 1e-12);
  // Cm / (2 (C0 + CL)^2): 7 fF, 3 pF, 18 pF = 7.94 ppm per pF
  near(xtal.pullability(7e-15, 3e-12, 18e-12), 7.937, 1e-3);
  // gm,crit = 4 ESR (2 pi f)^2 (C0 + CL)^2 for 16 MHz, 40 ohm, 3 pF, 18 pF
  near(xtal.gmCrit(40, 16e6, 3e-12, 18e-12), 4 * 40 * (2 * Math.PI * 16e6) ** 2 * (21e-12) ** 2, 1e-12);
  near(xtal.gmCrit(40, 16e6, 3e-12, 18e-12), 7.1e-4, 0.01);
  assert.ok(d.solve(state(d, { cl: 3e-12, cstray: 5e-12 })).warnings.some(w => /Stray capacitance is as large as the load/.test(w)));
  assert.equal(d.actions.some(a => a.id === 'place'), false);   // no placed circuit: the amplifier is the user's
});
test('crystal: apply writes the selected capacitors and the crystal CL', () => {
  const { ops } = placed('crystal', {}, {}, undefined, 'apply', [{ id: 'C5', type: 'cap', p: {} }, { id: 'C6', type: 'cap', p: {} }, { id: 'Y1', type: 'xtal', p: {} }]);
  assert.deepEqual(ops.map(o => [o.id, o.key, +(o.value * 1e12).toFixed(2)]), [['C5', 'c', 33], ['C6', 'c', 33], ['Y1', 'cl', 18]]);
});

/* ---------- 6. thermal ---------- */
test('thermal: the series ladder, Tj = Ta + P (JC + CS + SA), and the heatsink for a limit', () => {
  const l = therm.ladder(10, 25, 1.5, 0.5, 4);
  near(l.tj, 85, 1e-12); near(l.tc, 70, 1e-12); near(l.ts, 65, 1e-12);
  near(therm.rsaFor(10, 25, 125, 1.5, 0.5), 8, 1e-12);          // (125 - 25) / 10 - 2
  const d = calc('thermal'), r = d.solve(state(d, { p: 10, rjc: 1.5, rcs: 0.5, rsa: 4 }));
  near(out(r, 'Junction Tj').value, 85, 1e-12);
  near(out(r, 'Power limit').value, 100 / 6, 1e-12);
  const s = d.solve(state(d, { p: 10, rjc: 1.5, rcs: 0.5 }, {}, 'rsa'));
  near(out(s, 'Heatsink needed').value, 8, 1e-12);
  near(out(s, 'Junction Tj').value, 125, 1e-12);
  assert.ok(d.solve(state(d, { p: 100, rjc: 1.5, rcs: 0.5, rsa: 4 })).warnings.some(w => /above the 125 °C limit/.test(w)));
  assert.ok(d.solve(state(d, { p: 100, rjc: 1.5, rcs: 0.5 }, {}, 'rsa')).warnings.some(w => /No heatsink holds/.test(w)));
});
test('thermal: the note action writes the result as a text graphic', () => {
  const { ops, doc } = placed('thermal', {}, {}, undefined, 'note');
  assert.equal(ops[0].op, 'graphic');
  assert.match(doc.graphics[0].text, /Tj/);
});

/* ---------- the pickers' view: visuals build for every state ---------- */
test('every visual builds and holds finite numbers', () => {
  for (const id of mine) {
    const d = calc(id);
    for (const ch of [{}, { tab: 'monostable' }, { tab: 'noninverting' }, { tab: 'difference' }, { tab: 'summing' }, { tab: 'boost' }]) {
      const s = state(d, {}, ch), r = d.solve(s);
      for (const v of d.visuals(s, r)) {
        if (v.kind === 'xy') for (const se of v.series) for (const p of se.pts) assert.ok(isFinite(p[0]) && isFinite(p[1]), `${id} ${v.title}`);
        if (v.kind === 'bode') { const h = v.h(v.fStart * 3); assert.ok(isFinite(h[0]) && isFinite(h[1])); }
        if (v.kind === 'svg' || v.kind === 'schematic') assert.ok(!/NaN|undefined|Infinity/.test(v.svg), `${id} ${v.title}`);
      }
    }
  }
});
