// The pins a vendor part's symbol must not leave out (ui/src/panels/library/neededPins.ts) and their catalog records
// (tools/model-index/needed_pins.mjs). Run: node --test ui/tests/needed-pins.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { neededPins, nameOpenPins, saysOpenPins } from '../src/panels/library/neededPins.ts';
import { partEquiv } from '../src/panels/library/equivs.ts';
import { asSymbol, circuit, measure, needed, record, wirings } from '../../tools/model-index/needed_pins.mjs';

const LM311 = ['IN+', 'IN-', 'VCC+', 'VCC-', 'STROB', 'COL_OUT', 'EMIT_OUT'];
const fit = { type: 'comparator', class: 'approx', pinmap: [0, 1, 5, 2, 3], params: { hyst: 0, opendrain: 0, tpd: 2.3e-7 }, fit_err: { vol: 0.014 } };

test('a needed pin is named, whatever the vendor calls it, and an idle one is not', () => {
  assert.deepEqual(neededPins(LM311, fit), []);
  assert.deepEqual(neededPins(LM311, fit, [[6, 'EMIT_OUT']]), ['EMIT_OUT']);
  assert.deepEqual(neededPins(['3', '2', '7', '4', '6', '8'], { type: 'opamp', pinmap: [0, 1, 4, 2, 3] }, [[5, '8']]), ['8']);
});

test('supplies and enables by name, and every pin of a reference or regulator, as before', () => {
  assert.deepEqual(neededPins(['INP', 'INN', 'OUT', 'VCC', 'VEE', 'SHDN', 'NC'], { type: 'opamp', pinmap: [0, 1, 2, 3, 4] }), ['SHDN']);
  assert.deepEqual(neededPins(['2', '3', '4', '6'], { type: 'vref', pinmap: [3, 2] }), ['2', '3']);
});

const doc = { parts: [{ id: 'U1', type: 'comparator', p: { model: 'LM311', modelId: 'aa', pinmap: [0, 1, 5, 2, 3] } }], sheets: [{ doc: { parts: [{ id: 'U7', type: 'opamp', p: { model: 'LT1782', modelId: 'bb', pinmap: [0, 1, 4, 2, 3] } }] } }] };
const said = id => ({ message: `${id}: 2 subcircuit pin(s) of X are not connected by the pin map. Tied to ground through 1 GΩ.`, fix: 'Check the pin map if the part has enable / supply pins.', parts: [id] });

test('a saved circuit: the message names the pin that matters, any other message stays', () => {
  const other = { message: 'Something else.', parts: ['U1'] }, idle = said('U7');
  assert.equal(saysOpenPins([other]), false);
  assert.equal(saysOpenPins([idle]), true);
  const out = nameOpenPins([said('U1'), idle, other], doc, id => (id === 'aa' ? [[6, 'EMIT_OUT']] : undefined));
  assert.equal(out[0].message, 'LM311 on U1: pin EMIT_OUT is open. The output may be wrong.');
  assert.equal(out[0].fix, 'Place it from the library with all its pins.');
  assert.equal(out[1], idle);
  assert.equal(out[2], other);
  assert.match(nameOpenPins([said('U1')], doc, () => [[4, 'GND'], [6, 'LE']])[0].message, /^LM311 on U1: pins GND, LE are open\. /);
  // the pin is wired in this circuit's own pin map: not open
  const d = said('U1');
  assert.equal(nameOpenPins([d], doc, () => [[5, 'COL_OUT']])[0], d);
});

test('the tool asks only for symbols that leave out a pin the library would leave out', () => {
  const e = { id: 'aa', pins: LM311 };
  assert.equal(asSymbol(e, fit), true);
  assert.equal(asSymbol({ ...e, pins: LM311.slice(0, 6).concat('EN') }, fit), false);
  assert.equal(asSymbol({ ...e, pins: LM311.slice(0, 5) }, { ...fit, pinmap: [0, 1, 4, 2, 3] }), false);
  assert.equal(wirings([4, 6]).length, 6 + 9);
});

/** Simulate of a made-up LM311: low only with its emitter at V- or 0 V, and the strobe pin changes nothing but the high level. */
const fake = (needEmitter = true) => async text => {
  const d = JSON.parse(JSON.parse(text).doc), at = p => d.labels.find(l => l.at[0] === p[0])?.name ?? '0';
  const v = n => (n === '0' ? 0 : d.parts.find(p => p.type === 'vdc' && at(p.pins[0]) === n)?.p.v);
  const u = d.parts.find(p => p.id === 'DUT'), net = u.pins.map(at), box = u.type === 'subckt';
  const [ip, im, em] = box ? [net[0], net[1], net[6]] : [net[0], net[1], 'open'];
  const strobe = box && !net[4].startsWith('X') ? 0.2 : 0;
  if (v(ip) > v(im)) return v('VP') - strobe;
  if (!needEmitter) return 0.05 + (d.labels.some(l => l.name === 'VN') ? v('VN') : 0);
  return v(em) === undefined || v(em) > v('VP') - 0.1 ? v('VP') : v(em) + 0.05;
};

test('needed = wrong with the pin open and right with it wired, never a pin that only changes the result', async () => {
  const e = { id: 'aa', mpn: 'LM311', pins: LM311, file: 'x.lib' };
  const r = await measure(fake(), e, fit);
  assert.deepEqual(r.needs, [6]);
  assert.deepEqual(r.tie, { 6: 'n' });
  assert.equal(r.low, 6);
  assert.equal(r.supplies['5 V'].symbol.ok, false);
  assert.equal(r.supplies['5 V'].wired.ok, true);
  assert.deepEqual((await measure(fake(false), e, fit)).needs, []);
});

test('the live view gets the fit only when the needed pin is the low level, else a model that computes nothing', () => {
  const low = record(fit, { needs: [6], low: 6, pins: LM311 });
  assert.deepEqual(low.needs, [[6, 'EMIT_OUT']]);
  assert.deepEqual(partEquiv(low).pins, [0, 1, 5, 2, 6]);
  assert.equal(partEquiv(low).type, 'comparator');
  // no low-level pin: the vendor's own network follows every pin, a fitted block or a network over its limit does not
  const latch = { needs: [4, 6], low: null, pins: LM311 }, net = { equiv: { type: 'multi', p: {}, nodes: 3, units: [{ type: 'npn', p: {}, pins: [0, 1, 7] }] }, err: 0 };
  assert.equal(record(fit, latch, net).equiv.type, 'multi');
  assert.equal(record(fit, latch, { ...net, over_limit: true }).equiv.type, 'nport');
  assert.equal(record(fit, latch, { equiv: { type: 'multi', p: {}, units: [{ type: 'comparator', p: {}, pins: [0, 1, 2, 3, 4] }] }, err: 0 }).equiv.type, 'nport');
  const off = record({ ...fit, type: 'opamp' }, { needs: [6], low: null, pins: LM311 });
  assert.equal(off.equiv.type, 'nport');
});

test('a supply outside the part is no proof, nor is a follower that is only near', () => {
  const x = (a, ok, b) => ({ symbol: { v: [a], ok }, ...(b === undefined ? {} : { wired: { v: [b], ok: true } }) });
  const r = supplies => ({ type: 'opamp', needs: [5], supplies });
  assert.deepEqual(needed(r({ '+-5 V': x(0.46, false, 1.001), '5 V': x(2, true), '+-15 V': x(1, true), '+-2.5 V': x(0.24, false, 1.001) })), [5]);
  assert.deepEqual(needed(r({ '+-5 V': x(1, true), '5 V': x(2, true), '+-15 V': x(0, false, 1), '+-2.5 V': x(1, true) })), []);
  assert.deepEqual(needed(r({ '+-5 V': x(0.61, false, 0.982), '5 V': x(0.63, false), '+-15 V': x(0.85, false, 1.09), '+-2.5 V': x(0.15, false) })), []);
});

test('the circuit of the tool leaves the other pins where Simulate leaves them', () => {
  const d = JSON.parse(JSON.parse(circuit({ id: 'aa', mpn: 'LM311', pins: LM311 }, fit, ['5 V', 5, 0], { INP: 3, INN: 2 }, { 6: 'n' })).doc);
  assert.equal(d.parts.filter(p => p.type === 'res' && p.p.r === 1e9).length, 1);
  assert.equal(d.parts.find(p => p.id === 'DUT').pins[6][0], 0);
});
