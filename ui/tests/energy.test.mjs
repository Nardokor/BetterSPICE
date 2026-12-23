// The Energy view's arithmetic (ui/src/editor/energy.ts): part roles, power signs, stored-energy formulas, the ledger and
// the meter on synthetic circuits. Run: node --test ui/tests/energy.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { register } from 'node:module';
register('./ts-hooks.mjs', import.meta.url);
const E = await import('../src/editor/energy.ts');

const near = (a, b, tol = 1e-9, msg = '') => assert.ok(Math.abs(a - b) <= tol * Math.max(1, Math.abs(a), Math.abs(b)), `${msg} ${a} vs ${b}`);

test('roles: sources, loads, storage, magnetics, ground, everything else', () => {
  const c = (id, type, p) => E.classify({ id, type, p, pins: [] }).role;
  assert.equal(c('V1', 'vdc'), 'source');
  assert.equal(c('B1', 'battery'), 'source');
  assert.equal(c('E1', 'vcvs'), 'source');
  assert.equal(c('C1', 'cap'), 'cap');
  assert.equal(c('L1', 'ind'), 'ind');
  assert.equal(c('T1', 'xfmr'), 'magnetic');
  assert.equal(c('GND1', 'gnd'), 'skip');
  assert.equal(c('D1', 'diode'), 'loss');
  assert.equal(c('M1', 'nmos'), 'loss');
  assert.equal(c('R1', 'res'), 'loss');
  assert.equal(c('LED1', 'led'), 'load');
  assert.equal(c('M2', 'dcmotor'), 'load');
});

test('a resistor is the load by its name, a label, an own flag or a session override', () => {
  const c = (id, extra = {}, over) => E.classify({ id, type: 'res', p: { r: 1 }, pins: [], ...extra }, over).role;
  for (const id of ['RL', 'RL1', 'RLOAD', 'R_LOAD', 'LOAD', 'Rload2']) assert.equal(c(id), 'load', id);
  for (const id of ['R1', 'R12', 'RLIM', 'RF', 'RG1']) assert.equal(c(id), 'loss', id);
  assert.equal(c('R5', { label: 'Load' }), 'load');
  assert.equal(c('R5', { p: { r: 1, load: true } }), 'load');
  assert.equal(c('RL', { p: { r: 1, load: false } }), 'loss');
  assert.equal(c('R5', {}, new Map([['R5', true]])), 'load');
  assert.equal(c('RL', {}, new Map([['RL', false]])), 'loss');
});

test('values may be written as text', () => {
  const k = E.classify({ id: 'C1', type: 'cap', p: { c: '100u', esr: '30m' }, pins: [] });
  near(k.val, 100e-6); near(k.series, 0.03);
  const l = E.classify({ id: 'L1', type: 'ind', p: { l: '47u', dcr: 0.03, rp: '10k' }, pins: [] });
  near(l.val, 47e-6); near(l.series, 0.03); near(l.rp, 1e4);
  const bad = E.classify({ id: 'C2', type: 'cap', p: { c: 'abc' }, pins: [] });
  near(bad.val, 1e-6, 1e-12, 'a value that does not parse falls back to the default');
});

test('power sign: a resistor takes, a delivering source gives', () => {
  // resistor, 5 V across it, current 1 A into pin 0: takes 5 W
  near(E.pinPower([5, 0], [1, -1]), 5);
  // 12 V source with pin 0 the + terminal: the current INTO + is negative when it delivers: p = -12 W for 1 A
  near(E.pinPower([12, 0], [-1, 1]), -12);
  // a charging battery takes power: current into + is positive
  near(E.pinPower([12, 0], [0.5, -0.5]), 6);
  // a three pin part (transistor): Vce 6 V, Ic 1 A, Ib 10 mA into the base at 0.7 V, emitter at 0
  near(E.pinPower([6, 0.7, 0], [1, 0.01, -1.01]), 6.007);
  // non-finite pins are skipped, not poisoned
  near(E.pinPower([5, NaN], [1, -1]), 5);
});

test('stored energy: 1/2 C V^2 and 1/2 L I^2, less the series drop', () => {
  near(E.capEnergy(1e-6, 10, 0), 50e-6);
  near(E.capEnergy(1e-6, 10, 2, 1), 0.5 * 1e-6 * 64, 1e-12, 'ESR drop of 2 V leaves 8 V on the capacitance');
  near(E.indEnergy(1e-3, 2), 2e-3);
  near(E.indEnergy(1e-3, 2, 10, 10), 0.5e-3 * 1, 1e-12, 'a 10 ohm parallel loss takes 1 A of the 2 A');
  assert.equal(E.capEnergy(1e-6, 0, 0), 0);
});

test('split: loss + stored = the power taken', () => {
  const cap = E.classify({ id: 'C1', type: 'cap', p: { c: 1e-6, esr: 0.5 }, pins: [] });
  let s = E.splitPower(cap, 3, 4, 2); // P = 3 W, ESR loss = 4 * 0.5 = 2 W
  near(s.loss, 2); near(s.stored, 1); near(s.loss + s.stored, 3);
  const ind = E.classify({ id: 'L1', type: 'ind', p: { l: 1e-3, dcr: 0.1, rp: 100 }, pins: [] });
  s = E.splitPower(ind, 10, 10, 2); // DCR 0.4 W, parallel 1 W
  near(s.loss, 1.4); near(s.stored, 8.6);
  const res = E.classify({ id: 'R1', type: 'res', p: { r: 1 }, pins: [] });
  s = E.splitPower(res, 5, 5, 1);
  near(s.loss, 5); near(s.stored, 0);
});

const row = (id, type, role, p, extra = {}) => ({ id, type, role, p, loss: role === 'cap' || role === 'ind' ? 0 : role === 'source' ? 0 : p, stored: 0, energy: null, ...extra });

test('ledger: a balanced circuit leaves no residual and gives the efficiency', () => {
  // 12 W in: 9 W to the load, 2 W in the switch, 0.5 W in the inductor's DCR, 0.5 W raising the stored energy
  const rows = [
    row('V1', 'vdc', 'source', -12), row('RL', 'res', 'load', 9), row('M1', 'nmos', 'loss', 2),
    { id: 'L1', type: 'ind', role: 'ind', p: 1, loss: 0.5, stored: 0.5, energy: 1e-3 },
  ];
  const L = E.sumLedger(rows, 1e-3, 'instant', null);
  near(L.input, 12); near(L.load, 9); near(L.loss, 2.5); near(L.stored, 0.5); near(L.residual, 0, 1e-12);
  assert.ok(L.balanced);
  near(L.efficiency, 0.75);
  near(L.energy, 1e-3);
  assert.equal(L.rows[0].id, 'V1', 'rows come biggest power first');
});

test('ledger: a missing current shows as a residual', () => {
  const rows = [row('V1', 'vdc', 'source', -12), row('RL', 'res', 'load', 9), row('M1', 'nmos', 'loss', 2)];
  const L = E.sumLedger(rows, 0, 'instant', null);
  near(L.residual, 1);
  assert.ok(!L.balanced);
  assert.ok(L.residualRel > 0.05);
});

test('ledger: a returning inductor makes the stored change negative; a charging battery is negative input', () => {
  const L = E.sumLedger([row('V1', 'vdc', 'source', -3), row('RL', 'res', 'load', 5), { id: 'L1', type: 'ind', role: 'ind', p: -2, loss: 0, stored: -2, energy: 1 }], 0, 'instant', null);
  near(L.stored, -2); near(L.residual, 0, 1e-12);
  const B = E.sumLedger([row('V1', 'vdc', 'source', -10), row('B1', 'battery', 'source', 4), row('RL', 'res', 'load', 6)], 0, 'instant', null);
  near(B.input, 6, 1e-12, 'net of the charging battery'); near(B.residual, 0, 1e-12);
});

test('ledger: no load, no efficiency', () => {
  const L = E.sumLedger([row('V1', 'vdc', 'source', -1), row('R1', 'res', 'loss', 1)], 0, 'instant', null);
  assert.equal(L.efficiency, null);
});

test('band width: log scale over three decades, none below', () => {
  const ref = 10;
  near(E.bandWidth(10, ref), 9); near(E.bandWidth(-10, ref), 9);
  near(E.bandWidth(0.0100001, ref), 1.2, 1e-4, 'a thousandth of the biggest is the thinnest band');
  assert.equal(E.bandWidth(0.009, ref), 0, 'below a thousandth of the biggest is not drawn');
  assert.ok(E.bandWidth(1, ref) > E.bandWidth(0.1, ref) && E.bandWidth(0.1, ref) > E.bandWidth(0.02, ref));
  assert.equal(E.bandWidth(1, 0), 0);
});

/* ------------------------------------------------------------------------------- the meter on an RC charge */
function rcDoc(extra = {}) {
  return {
    bsc: 1, name: 'rc', sim: {}, wires: [[0, 0, 4, 0]], labels: [], probes: [],
    parts: [
      { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } },
      { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } },
      { id: 'C1', type: 'cap', pins: [[4, 0], [4, 4]], p: { c: 1e-6, ...extra } },
      { id: 'GND1', type: 'gnd', pins: [[0, 4]] },
    ],
  };
}
const NOP = new Map([['0,0', 1], ['4,0', 2], ['0,4', 0], ['4,4', 0]]);
function rcFrame(t, vs = 5, r = 1000, c = 1e-6) {
  const tau = r * c, vc = vs * (1 - Math.exp(-t / tau)), i = (vs - vc) / r;
  return { t, nodeV: [0, vs, vc], pinI: [[-i, i], [i, -i], [i, -i], [0]], netOfPoint: NOP, wireI: [i] };
}

test('meter: RC charge balances every frame and the energy check agrees', () => {
  const doc = rcDoc(), m = new E.EnergyMeter();
  let wall = 1000;
  for (let k = 0; k <= 400; k++, wall += 16) m.push(doc, rcFrame(k * 2e-6), wall);
  for (const avg of [false, true]) {
    const L = m.ledger(avg);
    assert.ok(L, 'a ledger');
    assert.ok(L.balanced, `balanced (${avg ? 'average' : 'instant'}): residual ${L.residual}`);
    assert.ok(Math.abs(L.residual) < 1e-9 * Math.max(1, L.gross), 'residual at rounding level');
    assert.equal(L.mode, avg ? 'average' : 'instant');
    assert.equal(L.rows.length, 3, 'ground is not a row');
    assert.equal(L.efficiency, null, 'no load marked: no efficiency');
    // the source gives, the resistor heats, the capacitor stores
    const by = Object.fromEntries(L.rows.map(r => [r.id, r]));
    assert.ok(by.V1.p < 0 && by.R1.p > 0 && by.C1.p > 0);
    assert.ok(L.check, 'the energy check exists after two frames');
    assert.ok(L.check.rel < 0.02, `dE/dt from 1/2 C V^2 (${L.check.dEdt}) against the power into C (${L.check.storedPower})`);
  }
  // wire carries the source power: V * I along a -> b
  near(m.wirePower(false)[0], 5 * rcFrame(400 * 2e-6).wireI[0]);
  assert.ok(m.wireRef > 0 && m.partRef > 0);
});

test('meter: the instant ledger is the last frame, the average lags behind it', () => {
  const doc = rcDoc(), m = new E.EnergyMeter();
  let wall = 0;
  for (let k = 0; k <= 200; k++, wall += 16) m.push(doc, rcFrame(k * 1e-5), wall);
  const inst = m.ledger(false), avg = m.ledger(true);
  const now = rcFrame(200 * 1e-5), i = now.pinI[1][0];
  near(inst.input, 5 * i, 1e-9);
  // the charging current falls with time: the average over the recent past is higher than the last value
  assert.ok(avg.input > inst.input, `${avg.input} > ${inst.input}`);
});

test('meter: ESR and the energy of the capacitance itself', () => {
  // a capacitor with 1 ohm ESR charging through 1k: the pin voltage carries the ESR drop
  const doc = rcDoc({ esr: 1 }), m = new E.EnergyMeter();
  const tau = 1001 * 1e-6;
  const fr = t => { const vc = 5 * (1 - Math.exp(-t / tau)), i = (5 - vc) / 1001, vp = vc + i * 1; return { t, nodeV: [0, 5, vp], pinI: [[-i, i], [i, -i], [i, -i], [0]], netOfPoint: NOP, wireI: [i], vc, i }; };
  let wall = 0;
  for (let k = 0; k <= 300; k++, wall += 16) m.push(doc, fr(k * 2e-6), wall);
  const L = m.ledger(false), c = L.rows.find(r => r.id === 'C1'), last = fr(300 * 2e-6);
  near(c.loss, last.i * last.i * 1, 1e-9, 'ESR loss is I^2 R');
  near(c.energy, 0.5 * 1e-6 * last.vc * last.vc, 1e-6, 'energy is on the capacitance, not the pins');
  assert.ok(L.balanced);
  assert.ok(L.check.rel < 0.02, `check ${L.check.rel}`);
});

test('meter: fill follows the energy against its own peak and decays', () => {
  const doc = rcDoc(), m = new E.EnergyMeter();
  let wall = 0;
  // charge 0 -> 5 V, then discharge by running time backwards (a fresh moment each frame, so the run is not read as a restart)
  const vs = [];
  for (let k = 0; k <= 100; k++) vs.push(5 * k / 100);
  for (let k = 100; k >= 0; k--) vs.push(5 * k / 100);
  let t = 0;
  const fr = v => ({ t: (t += 1e-5), nodeV: [0, 5, v], pinI: [[0, 0], [0, 0], [0, 0], [0]], netOfPoint: NOP, wireI: [0] });
  const fills = [];
  for (const v of vs) { m.push(doc, fr(v), wall); wall += 16; fills.push(m.fill(2, false)); }
  assert.ok(Number.isNaN(m.fill(1, false)), 'a resistor has no fill');
  near(fills[100], 1, 1e-6);
  near(fills[vs.length - 1], 0, 1e-6, 'empty at the end');
  assert.ok(fills[150] < fills[120] && fills[120] < 1, 'falls as it discharges');
  near(fills[150], (2.5 / 5) ** 2 * 1, 0.02, '2.5 V of 5 V is a quarter of the energy');
});

test('meter: a restart (reset) and a different circuit start the figures over', () => {
  const m = new E.EnergyMeter();
  let wall = 0;
  const doc = rcDoc();
  for (let k = 0; k < 20; k++, wall += 16) m.push(doc, rcFrame(k * 1e-5), wall);
  const before = m.frames;
  m.push(doc, rcFrame(1e-6), wall += 16); // older than the last: the wires only, the parts stay
  assert.equal(m.frames, before);
  m.reset(); // what the driver does when the frame goes away (a restart)
  m.push(doc, rcFrame(1e-6), wall += 16);
  assert.equal(m.frames, 1);
  const doc2 = { ...rcDoc(), parts: rcDoc().parts.slice(0, 3) }; // GND1 gone: another part list
  m.push(doc2, rcFrame(2e-6), wall += 16);
  assert.equal(m.plan.ids.length, 3);
  assert.equal(m.frames, 1);
});

test('meter: a part without pin currents is named, not guessed', () => {
  const doc = rcDoc(), m = new E.EnergyMeter();
  const f = rcFrame(1e-4);
  f.pinI[1] = null;
  m.push(doc, f, 0);
  const L = m.ledger(false);
  assert.deepEqual(L.unread, ['R1']);
  assert.ok(!L.balanced, 'the missing resistor leaves a residual');
});

test('meter: a repeated moment refreshes the instant figures and leaves the count', () => {
  const doc = rcDoc(), m = new E.EnergyMeter();
  m.push(doc, rcFrame(1e-4), 0);
  const n = m.frames;
  const again = m.push(doc, rcFrame(1e-4), 500);
  assert.equal(again, false);
  assert.equal(m.frames, n);
});

test('meter: sheet boxes count by the current into their pins', () => {
  const doc = { ...rcDoc(), parts: rcDoc().parts.slice(0, 2).concat([rcDoc().parts[3]]), sheets: [{ id: 'S1', name: 'box', at: [4, 0], size: [4, 4], pins: [{ name: 'A', side: 'l', offset: 0 }, { name: 'G', side: 'l', offset: 4 }], doc: { bsc: 1, name: 'in', sim: {}, parts: [], wires: [], labels: [], probes: [] } }] };
  const i = 0.004, v = 4;
  const nodeV = [0, 5, v];
  const f = { t: 1e-3, nodeV, pinI: [[-i, i], [i, -i], [0]], netOfPoint: NOP, wireI: [i], pinCur: new Map([['4,0', i], ['4,4', -i]]) };
  const m = new E.EnergyMeter();
  m.push(doc, f, 0);
  const L = m.ledger(false);
  const mod = L.rows.find(r => r.role === 'module');
  near(mod.p, i * v);
  assert.ok(L.balanced, `residual ${L.residual}`);
});

test('meter: a power flag with a voltage is a source and gives what its net takes', () => {
  // R1 (the flag's net to C1) and a sheet box hang on +5V. A plain flag on the other net is only a name
  const doc = {
    bsc: 1, name: 'rail', sim: {}, wires: [[0, 0, 4, 0]], labels: [], probes: [],
    parts: rcDoc().parts.slice(1),
    power: [{ net: '+5V', at: [0, 0], style: 'bar', v: 5 }, { net: '+5V', at: [0, 0], style: 'bar', v: 5 }, { net: 'OUT', at: [4, 0], style: 'bar' }],
    sheets: [{ id: 'S1', name: 'box', at: [0, 0], size: [4, 4], pins: [{ name: 'A', side: 'l', offset: 0 }, { name: 'G', side: 'l', offset: 4 }], doc: { bsc: 1, name: 'in', sim: {}, parts: [], wires: [], labels: [], probes: [] } }],
  };
  const i = 1e-3, box = 2e-3, m = new E.EnergyMeter();
  m.push(doc, { t: 1e-3, nodeV: [0, 5, 4], pinI: [[i, -i], [i, -i], [0]], netOfPoint: NOP, wireI: [i], pinCur: new Map([['0,0', box], ['0,4', -box]]) }, 0);
  const L = m.ledger(false), rows = L.rows.filter(r => r.role === 'source');
  assert.deepEqual(rows.map(r => [r.id, r.type, r.pick]), [['+5V', 'power', 'pw:+5V@0,0']]);
  near(rows[0].p, -5 * (i + box));
  near(L.input, 5 * (i + box));
  assert.ok(L.balanced, `residual ${L.residual}`);
});

/* ------------------------------------------------------------------------------- the engine's stored frames */
const { SnapRing } = await import('../src/engine/live/snaps.ts');

test('snap ring: the frames after a time, thinned to about max, the newest always kept', () => {
  const r = new SnapRing();
  for (let k = 1; k <= 10; k++) r.push(k, Float64Array.from([k, -k]), Float64Array.from([10 * k, 20 * k, 30 * k]));
  let g = r.range(5, 100);
  assert.equal(g.n, 5); assert.equal(g.rec, 1 + 2 + 3); assert.equal(g.nv, 2);
  assert.deepEqual(Array.from(g.data.subarray(0, 6)), [6, 6, -6, 60, 120, 180]);
  g = r.range(0, 3);
  assert.ok(g.n <= 4 && g.n >= 3, `thinned: ${g.n}`);
  assert.equal(g.data[(g.n - 1) * g.rec], 10, 'the newest frame is kept');
  assert.equal(r.range(10, 5), null, 'nothing newer than the newest');
  assert.equal(new SnapRing().range(0, 5), null);
});

test('meter: stored frames weighted by time give the true average of a square wave', () => {
  // 10 V across 100 ohm, on for 40 % of each 10 us period: 1 W while on, 0.4 W on average
  const doc = { bsc: 1, name: 'sq', sim: {}, wires: [], labels: [], probes: [], parts: [
    { id: 'V1', type: 'vpulse', pins: [[0, 0], [0, 4]], p: {} },
    { id: 'RL', type: 'res', pins: [[0, 0], [0, 4]], p: { r: 100 } },
    { id: 'GND1', type: 'gnd', pins: [[0, 4]] }] };
  const nop = new Map([['0,0', 1], ['0,4', 0]]);
  const T = 10e-6, frames = [];
  for (let k = 0; k < 3000; k++) {
    const t = k * T / 100, on = (t % T) < 0.4 * T, v = on ? 10 : 0, i = v / 100;
    frames.push({ t, nodeV: [0, v], pinI: [[-i, i], [i, -i], [0]], netOfPoint: nop });
  }
  const m = new E.EnergyMeter();
  assert.equal(m.pushDense(doc, frames, 5 * T), 3000);
  const L = m.ledger(true);
  near(L.rows.find(r => r.id === 'RL').p, 0.4, 0.03);
  near(L.input, 0.4, 0.03);
  assert.ok(L.balanced && Math.abs(L.residual) < 1e-12);
  assert.equal(m.ledger(false).input, frames[2999].nodeV[1] * frames[2999].pinI[1][0], 'instant: the last frame');
  // frames out of order or repeated are not taken twice; a restart is the driver's to see (reset)
  assert.equal(m.pushDense(doc, [frames[2999]], 5 * T), 0);
  assert.equal(m.pushDense(doc, [frames[5]], 5 * T), 0, 'an older frame is skipped (the display frame can run ahead of the stored ones)');
  m.reset();
  assert.equal(m.pushDense(doc, [frames[5]], 5 * T), 1);
  assert.equal(m.frames, 1);
});

test('transformer: the energy of the coupled windings, 1/2 L1 i1^2 + 1/2 L2 i2^2 + M i1 i2', () => {
  const x = E.classify({ id: 'T1', type: 'xfmr', p: { lp: 1e-3, ratio: 2, k: 0.5 }, pins: [] });
  assert.equal(x.role, 'magnetic'); assert.ok(x.hasEnergy);
  // l2 = 4 mH, M = 0.5 sqrt(1m * 4m) = 1 mH; i1 = 2 A, i2 = 1 A
  near(E.splitPower(x, 3, 0, 2, 1).energy, 0.5e-3 * 4 + 0.5 * 4e-3 * 1 + 1e-3 * 2, 1e-12);
  near(E.splitPower(x, 3, 0, 2, 1).stored, 3);
  const other = E.classify({ id: 'T2', type: 'xfmr_wdg', p: {}, pins: [] });
  assert.equal(other.role, 'magnetic'); assert.ok(!other.hasEnergy);
  assert.ok(Number.isNaN(E.splitPower(other, 3, 0, 2, 1).energy), 'a winding set whose energy is not modelled has none');
});

test('ledger: the energy check is a fraction of the gross power', () => {
  const rows = [row('V1', 'vdc', 'source', -10), row('R1', 'res', 'loss', 10)];
  const L = E.sumLedger(rows, 0, 'instant', { storedPower: 0.002, dEdt: 0.001, diff: -0.001, rel: 1 });
  near(L.check.rel, 0.001 / 10, 1e-12);
});

test('ledger: an average that cannot be trusted says so instead of giving figures', () => {
  const ok = [row('V1', 'vdc', 'source', -10), row('RL', 'res', 'load', 9), row('M1', 'nmos', 'loss', 1)];
  assert.ok(E.sumLedger(ok, 0, 'average', null).measurable);
  // a switch that gives power on average is the switching edges on the wrong part
  const neg = [row('V1', 'vdc', 'source', -10), row('RL', 'res', 'load', 9), row('M1', 'nmos', 'loss', -1)];
  const a = E.sumLedger(neg, 0, 'average', null);
  assert.ok(!a.measurable && /M1/.test(a.reason), a.reason);
  assert.ok(E.sumLedger(neg, 0, 'instant', null).measurable, 'one frame is what it is');
  // a little negative is noise, not a verdict
  assert.ok(E.sumLedger([row('V1', 'vdc', 'source', -10), row('RL', 'res', 'load', 10.05), row('M1', 'nmos', 'loss', -0.05)], 0, 'average', null).measurable);
  // the stored energy not changing the way the power into it says
  const c = E.sumLedger(ok, 0, 'average', { storedPower: 1, dEdt: 3, diff: 2, rel: 0 });
  assert.ok(!c.measurable && /coarse/.test(c.reason));
  // more out than in
  const eff = E.sumLedger([row('V1', 'vdc', 'source', -10), row('RL', 'res', 'load', 10.6), row('M1', 'nmos', 'loss', -0.6)], 0, 'average', null);
  assert.ok(!eff.measurable);
});

test('meter: a young average is the mean of the frames so far, not the first frame', () => {
  const doc = { bsc: 1, name: 'sq', sim: {}, wires: [], labels: [], probes: [], parts: [
    { id: 'V1', type: 'vpulse', pins: [[0, 0], [0, 4]], p: {} },
    { id: 'RL', type: 'res', pins: [[0, 0], [0, 4]], p: { r: 100 } },
    { id: 'GND1', type: 'gnd', pins: [[0, 4]] }] };
  const nop = new Map([['0,0', 1], ['0,4', 0]]);
  const T = 10e-6, frames = [];
  // the first frame lands on a pulse (1 W): an exponential average that starts there would read 1 W for a long while
  for (let k = 0; k < 300; k++) { const t = k * T / 100, v = (t % T) < 0.4 * T ? 10 : 0, i = v / 100; frames.push({ t, nodeV: [0, v], pinI: [[-i, i], [i, -i], [0]], netOfPoint: nop }); }
  const m = new E.EnergyMeter();
  m.pushDense(doc, frames, 50 * T);
  near(m.ledger(true).input, 0.4, 0.06);
});

test('meter: pushStill shows one recorded moment, average and instant alike, and keeps the scale it learned', () => {
  const doc = rcDoc(), m = new E.EnergyMeter();
  let wall = 0;
  for (let k = 0; k <= 200; k++, wall += 16) m.push(doc, rcFrame(k * 1e-5), wall);
  const liveRef = m.wireRef;
  // the paused playhead on an early moment and then a later one: the figures are those moments', not a blend with the live run
  for (const t of [2e-5, 1.2e-3]) {
    m.pushStill(doc, rcFrame(t), undefined);
    const f = rcFrame(t), i = f.pinI[1][0];
    near(m.ledger(false).input, 5 * i, 1e-9);
    near(m.ledger(true).input, 5 * i, 1e-9);
    near(m.wirePower(true)[0], 5 * f.wireI[0], 1e-9);
  }
  assert.ok(m.wireRef >= liveRef, 'the band scale is not lost when the playhead moves');
});

test('ledger: switching loss is a row of its own, outside the balance, and lowers the efficiency', () => {
  // the ideal circuit: 12 W in, 10 W to the load, 2 W conduction; 3 W of switching loss come on top
  const rows = [row('V1', 'vdc', 'source', -12), row('RL', 'res', 'load', 10), row('M1', 'nmos', 'loss', 1.5, { sw: 3 }), row('D1', 'diode', 'loss', 0.5)];
  const L = E.sumLedger(rows, 0, 'average', null);
  near(L.switching, 3); near(L.loss, 2); near(L.residual, 0, 1e-12); assert.ok(L.balanced);
  near(L.efficiency, 10 / 15);
  assert.equal(E.sumLedger([row('V1', 'vdc', 'source', -1)], 0, 'instant', null).switching, null, 'no loss model: no row');
});

test('meter: p_sw of a frame reaches the ledger, and goes with the loss model', () => {
  const doc = { bsc: 1, name: 't', wires: [], labels: [], probes: [], parts: [
    { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 10 } }, { id: 'M1', type: 'nmos', pins: [[0, 0], [2, 2], [0, 4]], p: { loss_model: 1 } }] };
  const net = new Map([['0,0', 1], ['0,4', 0], ['2,2', 2]]);
  const frame = (t, extra) => ({ t, nodeV: [0, 10, 5], pinI: [[-0.1, 0.1], [0.1, 0, -0.1]], netOfPoint: net, extra });
  const m = new E.EnergyMeter();
  m.push(doc, frame(1e-3, { M1: { p_sw: 0.25, p_cond: 1 } }), 0);
  near(m.ledger(true).switching, 0.25);
  near(m.ledger(true).rows.find(r => r.id === 'M1').sw, 0.25);
  near(m.switching('M1'), 0.25); assert.equal(m.switching('V1'), 0);
  m.push(doc, frame(2e-3, { M1: {} }), 16);
  assert.equal(m.ledger(true).switching, null);
});
