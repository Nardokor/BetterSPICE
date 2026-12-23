// The voltage divider calculator, Solve mode: any three of Vs, R1, R2 and Vout given and the fourth worked out, checked
// against the closed form Vout = Vs R2 / (R1 + R2) (and R2' = R2 || RL with a load), against each other (round trips)
// and for impossible inputs. Also the engineering input ("4k7", "3V3") and the place / apply buttons in every mode.
// Run: node --test ui/tests/calc-divider.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const divider = (await vite.ssrLoadModule('/src/calc/defs/divider.ts')).default;
const D = await vite.ssrLoadModule('/src/calc/defs/divider.ts');
const { parseEng } = await vite.ssrLoadModule('/src/engine/format.ts');
const { parseFieldText, ownPrefix, fieldValue } = await vite.ssrLoadModule('/src/calc/lib/num.ts');
const { applyOp, emptyDoc } = await vite.ssrLoadModule('/src/editor/docops.ts');
const P = await vite.ssrLoadModule('/src/calc/prep.ts');

const near = (a, b, rel, what) => assert.ok(Math.abs(a / b - 1) <= rel, `${what}: ${a} vs ${b}`);
const K = (vs, r1, r2, vo) => ({ vs, r1, r2, vo });
/** the state the window holds: fields from the defaults, choices, the solved field */
function st(c = {}, v = {}, solve) {
  return { v: { ...Object.fromEntries(divider.fields.map(f => [f.key, f.value])), ...v }, c: { ...Object.fromEntries(divider.choices.map(x => [x.key, x.value])), ...c }, solve: solve ?? divider.solveDefault };
}
const out = (r, label) => r.outputs.find(o => o.label.startsWith(label)).value;

// ---------------------------------------------------------------- the four unknowns
test('Vout from Vs, R1, R2: 5 V over 4.7k and 9.1k is 3.2971 V (closed form), 12 V over 1k and 1k is 6 V', () => {
  const a = D.solveDivider('vo', K(5, 4700, 9100, NaN));
  assert.ok(a.ok); near(a.vo, 5 * 9100 / 13800, 1e-12, 'vo');
  const b = D.solveDivider('vo', K(12, 1000, 1000, 0));
  assert.equal(b.vo, 6);
});
test('R1 from Vs, R2, Vout: 5 V to 3.3 V over 10k needs 5.1515k, and 12 V to 5 V over 10k needs 14k', () => {
  const a = D.solveDivider('r1', K(5, NaN, 10e3, 3.3));
  near(a.r1, 10e3 * (5 / 3.3 - 1), 1e-12, 'r1'); near(a.r1, 5151.515, 1e-6, 'r1 value');
  near(D.solveDivider('r1', K(12, 0, 10e3, 5)).r1, 14e3, 1e-12, '12 to 5');
});
test('R2 from Vs, R1, Vout: 5 V to 3.3 V over R1 = 4.7k needs 9.1235k, 9 V to 3 V over 10k needs 5k', () => {
  const a = D.solveDivider('r2', K(5, 4700, NaN, 3.3));
  near(a.r2, 4700 * 3.3 / (5 - 3.3), 1e-12, 'r2');
  near(D.solveDivider('r2', K(9, 10e3, NaN, 3)).r2, 5e3, 1e-12, '9 to 3');
});
test('Vs from R1, R2, Vout: 3.3 V out of 4.7k over 9.1k needs 5.0044 V, and 2.5 V out of two equal resistors needs 5 V', () => {
  const a = D.solveDivider('vs', K(NaN, 4700, 9100, 3.3));
  near(a.vs, 3.3 * 13800 / 9100, 1e-12, 'vs');
  near(D.solveDivider('vs', K(NaN, 1e3, 1e3, 2.5)).vs, 5, 1e-12, 'equal');
});

// ---------------------------------------------------------------- round trips and a load
test('round trip: solve each unknown from the other three of a known divider and get the known value back (with and without a load)', () => {
  const seeds = [[5, 4700, 9100], [12, 1e3, 1e3], [3.3, 100e3, 10e3], [24, 47e3, 3.3e3], [1.8, 2.2, 15], [48, 1e6, 12e3], [1e-3, 10, 1]];
  for (const rl of [Infinity, 100e3, 1e3, 22]) for (const [vs, r1, r2] of seeds) {
    const vo = D.solveDivider('vo', K(vs, r1, r2, NaN), rl).vo;
    const q = rl === Infinity ? r2 : r2 * rl / (r2 + rl);
    near(vo, vs * q / (r1 + q), 1e-12, 'closed form');
    const a = D.solveDivider('vs', K(NaN, r1, r2, vo), rl), b = D.solveDivider('r1', K(vs, NaN, r2, vo), rl), c = D.solveDivider('r2', K(vs, r1, NaN, vo), rl);
    near(a.vs, vs, 1e-9, `Vs ${vs} ${r1} ${r2} ${rl}`); near(b.r1, r1, 1e-9, `R1 ${vs} ${r1} ${r2} ${rl}`); near(c.r2, r2, 1e-9, `R2 ${vs} ${r1} ${r2} ${rl}`);
  }
});
test('a load across R2: 12 V over 10k and 10k into 10k gives 4 V (R2 || RL = 5k), and R2 for 6 V into that load is infinite so it is refused', () => {
  near(D.solveDivider('vo', K(12, 10e3, 10e3, 0), 10e3).vo, 4, 1e-12, 'loaded');
  const r = D.solveDivider('r2', K(12, 10e3, NaN, 6), 10e3);
  assert.equal(r.ok, false); assert.match(r.why, /cannot reach/); assert.match(r.why, /most it gives/);
});
test('figures: current, power in R1, R2 and the load, output resistance R1 || R2, and the powers add up to the supply power', () => {
  const f = D.dividerFigures(12, 10e3, 10e3, 10e3);
  near(f.i, 12 / 15e3, 1e-12, 'I'); near(f.pR1, f.i ** 2 * 10e3, 1e-12, 'P R1'); near(f.pR2, 16 / 10e3, 1e-12, 'P R2'); near(f.pLoad, 16 / 10e3, 1e-12, 'P load');
  near(f.pR1 + f.pR2 + f.pLoad, f.pTotal, 1e-12, 'power balance'); near(f.rout, 5e3, 1e-12, 'Rout'); near(f.unloaded, 6, 1e-12, 'no load');
  // Thevenin: the loaded output is Vth RL / (Rth + RL)
  near(f.vo, f.unloaded * 10e3 / (f.rout + 10e3), 1e-12, 'Thevenin');
});

// ---------------------------------------------------------------- impossible inputs
test('impossible inputs give a plain message, never a number: Vout above Vs, negatives, zeros, Vout at Vs', () => {
  const why = (u, k, rl) => { const r = D.solveDivider(u, k, rl); assert.equal(r.ok, false, `${u} ${JSON.stringify(k)}`); return r.why; };
  assert.match(why('r1', K(5, NaN, 10e3, 6)), /above Vs/);
  assert.match(why('r2', K(5, 10e3, NaN, 5.5)), /The output must be below the input/);
  assert.match(why('r1', K(5, NaN, 10e3, 5)), /equals Vs/);
  assert.match(why('vo', K(-5, 1e3, 1e3, 0)), /cannot be negative/);
  assert.match(why('vo', K(5, -1e3, 1e3, 0)), /R1 cannot be negative/);
  assert.match(why('vs', K(0, 1e3, -1, 3)), /R2 cannot be negative/);
  assert.match(why('r1', K(5, 0, 1e3, -1)), /Vout\)? cannot be negative/);
  assert.match(why('vo', K(5, 0, 1e3, 0)), /R1 cannot be zero/);
  assert.match(why('vo', K(5, 1e3, 0, 0)), /R2 cannot be zero/);
  assert.match(why('vo', K(0, 1e3, 1e3, 0)), /input voltage has to be above zero/);
  assert.match(why('r1', K(5, 0, 1e3, 0)), /output voltage must be above zero/);
  assert.match(why('vs', K(0, 1e3, 1e3, 0)), /output voltage has to be above zero/);
  assert.match(why('vo', K(NaN, 1e3, 1e3, 0)), /not a number/);
  assert.match(why('vo', K(5, 1e3, 1e3, 0), 0), /load has to be above zero/);
  assert.match(why('vo', K(5, 1e3, 1e3, 0), -5), /load has to be above zero/);
});
test('the value of the unknown field is never read: a stale or silly value in it changes nothing', () => {
  for (const junk of [NaN, -1, 0, 1e30, Infinity]) {
    near(D.solveDivider('vo', K(5, 4700, 9100, junk)).vo, 3.2971, 1e-4, 'vo');
    near(D.solveDivider('r1', K(5, junk, 10e3, 3.3)).r1, 5151.5, 1e-4, 'r1');
    near(D.solveDivider('r2', K(5, 4700, junk, 3.3)).r2, 9123.5, 1e-4, 'r2');
    near(D.solveDivider('vs', K(junk, 4700, 9100, 3.3)).vs, 5.0044, 1e-4, 'vs');
  }
});
test('extreme values answer at once and never throw (1e-12 to 1e308 in every field, every unknown)', () => {
  const t0 = Date.now();
  for (const u of ['vs', 'r1', 'r2', 'vo']) for (const key of ['vs', 'r1', 'r2', 'vo']) for (const x of [0, -1, 1e-12, 1e30, 1e308, Infinity, NaN]) for (const rl of [Infinity, 1e-3, 1e308]) {
    const k = K(5, 4700, 9100, 3.3); k[key] = x;
    D.solveDivider(u, k, rl);
    const s = st({ mode: 'solve', load: rl === Infinity ? 'no' : 'yes' }, { [key]: x, rl: rl === Infinity ? 1e5 : rl }, u);
    const r = divider.solve(s); divider.visuals?.(s, r); divider.formulas?.(s);
    for (const a of divider.actions) { if (!a.when || a.when(s, { selection: [], placeAt: [0, 0] })) a.ops(s, r, { selection: [], placeAt: [0, 0] }); }
  }
  assert.ok(Date.now() - t0 < 10000, 'quick');
});

// ---------------------------------------------------------------- the calculator in the window
test('Solve mode is the default and the window solves each field: the solved field is filled in the returned values', () => {
  assert.equal(divider.choices.find(c => c.key === 'mode').value, 'solve');
  for (const [solve, key, want] of [['vo', 'vo', 3.2971], ['vs', 'vs', 5], ['r1', 'r1', 4700], ['r2', 'r2', 9100]]) {
    // start from the solved divider, blank (wrong) the unknown, solve it back
    const s = st({}, { vs: 5, r1: 4700, r2: 9100, vo: 3.2971014, [key]: 1 }, solve);
    const r = divider.solve(s);
    near(r.v[key], want, 1e-5, `${solve} filled in`);
    assert.ok(r.outputs.length >= 6 && !r.warnings?.some(w => /no result/.test(w)), solve);
  }
});
test('Solve mode results: Vout, ratio, current, the power in each resistor, the output resistance, total power; a load adds its power and the unloaded output', () => {
  const r = divider.solve(st({}, { vs: 12, r1: 10e3, r2: 10e3 }, 'vo'));
  near(out(r, 'Output (Vout)'), 6, 1e-12, 'vout'); near(out(r, 'Ratio'), 0.5, 1e-12, 'ratio'); near(out(r, 'Divider current'), 0.6e-3, 1e-12, 'I');
  near(out(r, 'Power in R1'), 3.6e-3, 1e-12, 'P1'); near(out(r, 'Power in R2'), 3.6e-3, 1e-12, 'P2'); near(out(r, 'Output resistance'), 5e3, 1e-12, 'Rout'); near(out(r, 'Total power'), 7.2e-3, 1e-12, 'Ptot');
  assert.ok(!r.outputs.some(o => /load/i.test(o.label)));
  const l = divider.solve(st({ load: 'yes' }, { vs: 12, r1: 10e3, r2: 10e3, rl: 10e3 }, 'vo'));
  near(out(l, 'Output (Vout)'), 4, 1e-12, 'loaded'); near(out(l, 'Power in the load'), 16 / 1e4, 1e-12, 'P load'); near(out(l, 'Output with no load'), 6, 1e-12, 'no load');
  assert.ok(l.warnings.some(w => /load/.test(w)), 'a heavy load is called out');
});
test('solving R1 or R2 adds the nearest standard values as a note and the solved tile first', () => {
  const r = divider.solve(st({}, { vs: 5, r2: 10e3, vo: 3.3 }, 'r1'));
  assert.equal(r.outputs[0].label, 'R1 (top)'); near(r.outputs[0].value, 5151.515, 1e-6, 'R1 tile');
  assert.ok(r.notes.some(n => /Nearest E24: 5\.1\D+kΩ and 5\.6\D+kΩ/.test(n)), r.notes.join('|'));
});
test('a message instead of results for impossible values in the window: Vout above Vs, a load that cannot be met', () => {
  const r = divider.solve(st({}, { vs: 5, r2: 10e3, vo: 6 }, 'r1'));
  assert.equal(r.outputs.length, 0); assert.match(r.warnings[0], /above Vs/);
  assert.equal(divider.visuals(st({}, { vs: 5, r2: 10e3, vo: 6 }, 'r1'), r).length, 0);
  const l = divider.solve(st({ load: 'yes' }, { vs: 12, r1: 10e3, rl: 10e3, vo: 6 }, 'r2'));
  assert.equal(l.outputs.length, 0); assert.match(l.warnings[0], /cannot reach/);
});

// ---------------------------------------------------------------- pick mode kept
test('Pick from a series still gives the best E24 pair 4.7k over 9.1k for 3.3 V from 5 V, and a load changes it', () => {
  const s = st({ mode: 'pick', e: 'E24' }, { vin: 5, vout: 3.3, rtot: 10e3 });
  const r = divider.solve(s);
  assert.deepEqual([r.extra.best.r1, r.extra.best.r2], [4700, 9100]);
  assert.deepEqual(r.outputs.map(o => o.label), ['R1 (top)', 'R2 (bottom)', 'Output', 'Error', 'Divider current', 'Divider power']);
  const l = divider.solve(st({ mode: 'pick', e: 'E96', load: 'yes' }, { vin: 12, vout: 5, rtot: 20e3, rl: 1e3 }));
  near(l.extra.best.vout, 12 * (l.extra.best.r2 * 1e3 / (l.extra.best.r2 + 1e3)) / (l.extra.best.r1 + l.extra.best.r2 * 1e3 / (l.extra.best.r2 + 1e3)), 1e-12, 'loaded');
});
test('the fields shown follow the mode: Solve has Vs, R1, R2, Vout (all solvable), Pick has input, output, total', () => {
  const keys = c => divider.fields.filter(f => !f.when || f.when(st(c))).map(f => f.key);
  assert.deepEqual(keys({}), ['vs', 'r1', 'r2', 'vo']);
  assert.deepEqual(keys({ mode: 'pick' }), ['vin', 'vout', 'rtot']);
  assert.deepEqual(keys({ load: 'yes' }), ['vs', 'r1', 'r2', 'vo', 'rl']);
  assert.ok(divider.fields.filter(f => ['vs', 'r1', 'r2', 'vo'].includes(f.key)).every(f => f.solvable));
  assert.ok(!divider.fields.find(f => f.key === 'rl').solvable);
});

// ---------------------------------------------------------------- the picture and the buttons in every mode
test('the circuit drawing, the plot and the buttons work in every mode, solving every unknown, with and without a load', () => {
  const ctx = { selection: [], placeAt: [0, 0] };
  const cases = [
    st({ mode: 'pick' }, { vin: 5, vout: 3.3, rtot: 10e3 }),
    st({ mode: 'pick', load: 'yes' }, { vin: 12, vout: 5, rtot: 20e3, rl: 1e3 }),
    ...['vo', 'vs', 'r1', 'r2'].flatMap(u => [st({}, { vs: 5, r1: 4700, r2: 9100, vo: 3.3 }, u), st({ load: 'yes' }, { vs: 12, r1: 10e3, r2: 22e3, vo: 5, rl: 47e3 }, u)]),
  ];
  for (const s of cases) {
    const r = divider.solve(s), vis = divider.visuals(s, r);
    assert.ok(r.extra.best, `${s.c.mode} ${s.solve}`);
    assert.ok(vis.some(v => v.kind === 'schematic' && /R1/.test(v.svg)), 'circuit drawn');
    if (s.c.mode === 'pick') assert.ok(vis.some(v => v.kind === 'table')); else assert.ok(vis.some(v => v.kind === 'xy' && v.series[0].pts.every(p => isFinite(p[0]) && isFinite(p[1]))));
    const live = divider.actions.find(a => a.id === 'live'), op = divider.actions.find(a => a.id === 'op');
    assert.ok(live.when(s, ctx) && op.when(s, ctx));
    let d = emptyDoc('t');
    const one = P.prepare(d, divider, op, s, r, ctx, [-10, -10, 60, 40]);
    for (const o of one.ops) d = applyOp(d, o).doc;
    const types = d.parts.map(p => p.type), v1 = d.parts.find(p => p.id === 'V1');
    assert.equal(types.filter(t => t === 'res').length, s.c.load === 'yes' ? 3 : 2, 'R1, R2 and the load');
    near(v1.p.v, r.extra.vs, 1e-12, 'the source has the supply');
    // the circuit placed gives the output the calculator says: closed form from the placed values
    const rs = Object.fromEntries(d.parts.filter(p => p.type === 'res').map(p => [p.id, p.p.r])), q = rs.RLOAD ? rs.R2 * rs.RLOAD / (rs.R2 + rs.RLOAD) : rs.R2;
    near(r.extra.vs * q / (rs.R1 + q), r.extra.best.vout, 1e-9, 'placed circuit output');
    const m = one.open.measurements[0];
    assert.equal(m.signal, 'V(OUT)'); assert.ok(m.min < r.extra.best.vout && r.extra.best.vout < m.max);
    // apply to two selected resistors writes R1 and R2
    const sel = { selection: [{ id: 'R7', type: 'res', p: { r: 1 } }, { id: 'R8', type: 'res', p: { r: 1 } }], placeAt: [0, 0] };
    const ap = divider.actions.find(a => a.id === 'apply');
    assert.ok(ap.when(s, sel)); assert.ok(!ap.when(s, ctx));
    assert.deepEqual(ap.ops(s, r, sel), [{ op: 'set', id: 'R7', key: 'r', value: r.extra.best.r1 }, { op: 'set', id: 'R8', key: 'r', value: r.extra.best.r2 }]);
  }
});
test('buttons are not offered, and nothing is placed, when there is no divider to place', () => {
  const ctx = { selection: [], placeAt: [0, 0] };
  const s = st({}, { vs: 5, r2: 10e3, vo: 6 }, 'r1'), r = divider.solve(s);
  for (const a of divider.actions.filter(a => a.id !== 'apply')) { assert.ok(!a.when(s, ctx)); assert.deepEqual(a.ops(s, r, ctx), []); }
});
test('a selection of two resistors opens the calculator in Solve mode with their values and the output solved', () => {
  const sg = divider.suggest([{ id: 'R3', type: 'res', p: { r: 4700 } }, { id: 'R4', type: 'res', p: { r: 9100 } }]);
  assert.equal(sg.c.mode, 'solve'); assert.equal(sg.solve, 'vo'); assert.deepEqual([sg.v.r1, sg.v.r2], [4700, 9100]);
  assert.equal(divider.suggest([{ id: 'R3', type: 'res', p: { r: 4700 } }]), null);
});

// ---------------------------------------------------------------- engineering input
test('engineering input: 4k7, 10k, 1.5M, 3V3 (the unit letter as the decimal point), 2.2 kΩ, 1e3, 4R7 and 33m', () => {
  const p = (t, unit) => parseFieldText(t, unit, parseEng);
  assert.equal(p('4k7', 'Ω'), 4700); assert.equal(p('10k', 'Ω'), 10000); assert.equal(p('1.5M', 'Ω'), 1.5e6); assert.equal(p('1M5', 'Ω'), 1.5e6);
  assert.equal(p('3V3', 'V'), 3.3); assert.equal(p('3v3', 'V'), 3.3); assert.equal(p('12V', 'V'), 12); assert.equal(p('5', 'V'), 5); assert.equal(p('3.3', 'V'), 3.3);
  assert.equal(p('2.2 kΩ', 'Ω'), 2200); assert.equal(p('1e3', 'Ω'), 1000); assert.equal(p('4R7', 'Ω'), 4.7); assert.equal(p('33m', 'V'), 0.033);
  assert.equal(p('1V5', ''), parseEng('1V5')); // no unit: left to the plain parser, not a number
  assert.ok(Number.isNaN(p('1V5', '')), 'a V is no decimal point in a field without that unit');
  assert.ok(Number.isNaN(p('abc', 'V'))); assert.ok(Number.isNaN(p('3V3V', 'V'))); assert.ok(Number.isNaN(p('', 'V')));
  assert.equal(p('-3V3', 'V'), -3.3, 'a negative value parses (the calculator then says why it cannot use it)');
});
test('text with its own prefix is the value in the base unit, whatever the unit menu says (4k7 typed in a field shown in kΩ was read as 4.7 MΩ in the app)', () => {
  for (const t of ['4k7', '4.7k', '1M5', '1meg', '2u2', '4R7', '10k', '33m']) assert.ok(ownPrefix(t), t);
  for (const t of ['4.7', '10', '1e3', '3.3', '5', '12e']) assert.ok(!ownPrefix(t), t);
});
test('a value written with the base unit is in that unit, whatever the menu shows (hunt HN2: 470Ω in a field shown in kΩ was 470 kΩ)', () => {
  const RU = [['Ω', 1], ['kΩ', 1e3], ['MΩ', 1e6]];
  const kOhm = (t) => { const r = fieldValue(t, 'Ω', RU, 1e3, parseEng); return { si: r.si, own: r.own }; };
  // the field shows kΩ: a plain number is in kΩ, text with a prefix or with the unit itself is in ohms
  assert.deepEqual(kOhm('470'), { si: 470e3, own: false });
  assert.deepEqual(kOhm('470Ω'), { si: 470, own: true });
  assert.deepEqual(kOhm('4.7 ohm'), { si: 4.7, own: true });
  assert.deepEqual(kOhm('4.7ohms'), { si: 4.7, own: true });
  assert.deepEqual(kOhm('4.7kΩ'), { si: 4700, own: true });
  assert.deepEqual(kOhm('4k7'), { si: 4700, own: true });
  assert.deepEqual(kOhm('4R7'), { si: 4.7, own: true });
  assert.deepEqual(kOhm('100mΩ'), { si: 0.1, own: true });
  assert.equal(kOhm('2.2 MΩ').si, 2.2e6);
  assert.ok(Number.isNaN(kOhm('abc').si) && Number.isNaN(kOhm('1,5').si) && Number.isNaN(kOhm('kΩ').si));
  // a field in kHz: 50Hz is 50 Hz, 50 is 50 kHz
  assert.equal(fieldValue('50Hz', 'Hz', [['Hz', 1], ['kHz', 1e3]], 1e3, parseEng).si, 50);
  assert.equal(fieldValue('50', 'Hz', [['Hz', 1], ['kHz', 1e3]], 1e3, parseEng).si, 50e3);
  // a field in mm (base unit m, itself the milli letter): 2m is 2 milli as before, 2mm too
  assert.equal(fieldValue('2m', 'm', [['mm', 1e-3], ['mil', 25.4e-6]], 1e-3, parseEng).si, 2e-3);
  assert.equal(fieldValue('2mm', 'm', [['mm', 1e-3], ['mil', 25.4e-6]], 1e-3, parseEng).si, 2e-3);
  assert.equal(fieldValue('2', 'm', [['mm', 1e-3], ['mil', 25.4e-6]], 1e-3, parseEng).si, 2e-3);
  // a field without a unit menu (Vs): 3V3, 12V, 5 as before
  assert.deepEqual(fieldValue('3V3', 'V', undefined, 1, parseEng), { si: 3.3, own: false });
  assert.equal(fieldValue('12V', 'V', undefined, 1, parseEng).si, 12);
  assert.equal(fieldValue('10mV', 'V', undefined, 1, parseEng).si, 0.01);
});
test('two resistors selected: R1 offers the first, R2 the second (hunt HN6: both chips said "from RA" with RA\'s value)', async () => {
  const { fromParts } = await vite.ssrLoadModule('/src/calc/lib/fromParts.ts');
  const ctx = { selection: [{ id: 'RA', type: 'res', p: { r: 1000 } }, { id: 'RB', type: 'res', p: { r: 2000 } }] };
  const fromValue = (f, c) => fromParts(f.from, c.selection);
  const f = key => divider.fields.find(x => x.key === key);
  assert.deepEqual(fromValue(f('r1'), ctx), { v: 1000, why: 'from RA' });
  assert.deepEqual(fromValue(f('r2'), ctx), { v: 2000, why: 'from RB' });
  // one resistor selected: R1 takes it, R2 has nothing to offer
  assert.equal(fromValue(f('r2'), { ...ctx, selection: ctx.selection.slice(0, 1) }), null);
});
test('a number written with one of the menu units is in that unit (hunt HN7: 10mil in a mil field was 0.01 mil, 1in was 1 m, 1oz 1 mil)', () => {
  const MIL = 25.4e-6, W = [['mm', 1e-3], ['in', 0.0254], ['mil', MIL], ['cm', 1e-2]], T = [['µm', 1e-6], ['mil', MIL], ['oz', 35e-6]];
  const near = (a, b, t) => assert.ok(Math.abs(a / b - 1) < 1e-12, `${t}: ${a} vs ${b}`);
  for (const [t, units, mult, want, menu] of [['10mil', W, MIL, 10 * MIL, MIL], ['10 mil', W, MIL, 10 * MIL, MIL], ['1in', W, MIL, 0.0254, 0.0254], ['0.25mm', W, MIL, 0.25e-3, 1e-3],
    ['2cm', W, 1e-3, 0.02, 1e-2], ['1oz', T, 1e-6, 35e-6, 35e-6], ['35µm', T, MIL, 35e-6, 1e-6], ['4.7kΩ', [['Ω', 1], ['kΩ', 1e3], ['MΩ', 1e6]], 1e6, 4700, 1e3]]) {
    const r = fieldValue(t, 'm', units, mult, parseEng);
    near(r.si, want, t); assert.equal(r.menu, menu, t);
  }
  // plain numbers, prefixes and the old forms are unchanged
  near(fieldValue('10', 'm', W, MIL, parseEng).si, 10 * MIL, '10');
  near(fieldValue('35um', 'm', T, MIL, parseEng).si, 35e-6, '35um');
});
