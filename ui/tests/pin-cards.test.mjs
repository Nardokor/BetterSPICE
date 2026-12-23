// Pinned live values cards (P27, editor/pinCards.ts): part.card ({ dx, dy, fold }) is a view setting of the part like the
// slider ranges (editor/sliderKeep.ts): pinning, moving, folding and unpinning add no undo step and mark the circuit edited;
// Undo / Redo of circuit edits keep the card; delete + Undo brings it back; copy / paste carries it; save and open keep it.
// The card's rows are the Inspector's Live values rows (panels/inspector/liveRows.ts), with the capacitor's stored energy and
// the 555's Output state, which the Inspector shows too. New cards are placed clear of other cards.
// Run: node --test ui/tests/pin-cards.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const R = await vite.ssrLoadModule('/src/panels/inspector/liveRows.ts');
const P = await vite.ssrLoadModule('/src/editor/pinCards.ts');

const DOC = () => ({ bsc: 1, name: 't', wires: [[0, 4, 8, 4]], labels: [], probes: [],
  parts: [{ id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } }, { id: 'R1', type: 'res', pins: [[0, 0], [8, 0]], p: { r: 1000 } },
    { id: 'C1', type: 'cap', pins: [[8, 0], [8, 4]], p: { c: 1e-6 } }, { id: 'G1', type: 'gnd', pins: [[0, 4]] }] });
const part = id => C.doc.value.parts.find(p => p.id === id);
const pin = (id, card) => C.applyOps({ op: 'set', id, key: 'card', value: card }, 'user', { view: true });

test('cleanCard keeps { dx, dy, fold } and refuses anything else', () => {
  assert.deepEqual(D.cleanCard({ dx: 1.234567, dy: -2, fold: true, x: 9 }), { dx: 1.23, dy: -2, fold: true });
  assert.deepEqual(D.cleanCard({ dx: 3, dy: 4, fold: false }), { dx: 3, dy: 4 });
  for (const bad of [null, undefined, 5, 'x', {}, { dx: 1 }, { dx: NaN, dy: 1 }, { dx: '1', dy: 2 }]) assert.equal(D.cleanCard(bad), null, JSON.stringify(bad));
});

test('pinning, moving, folding and unpinning add no undo step and mark the circuit edited', () => {
  C.openDoc(DOC());
  assert.equal(C.canUndo.value, false);
  pin('R1', { dx: 3, dy: -2 });
  assert.deepEqual(part('R1').card, { dx: 3, dy: -2 });
  assert.equal(C.dirty.value, true);
  assert.equal(C.canUndo.value, false, 'no undo step');
  pin('R1', { dx: 5.5, dy: 1, fold: true });
  assert.deepEqual(part('R1').card, { dx: 5.5, dy: 1, fold: true });
  pin('R1', null);
  assert.equal(part('R1').card, undefined, 'unpinned: the key is gone');
  assert.equal(C.canUndo.value, false);
});

test('Undo and Redo of circuit edits keep the card; a move of the part keeps its offset', () => {
  C.openDoc(DOC());
  C.applyOps({ op: 'set', id: 'R1', key: 'r', value: 2200 });
  pin('R1', { dx: 4, dy: -3 });
  C.applyOps({ op: 'move', ids: ['R1'], dx: 2, dy: 1 });
  assert.deepEqual(part('R1').card, { dx: 4, dy: -3 }, 'the part moved, the offset stayed');
  assert.ok(C.undo()); assert.deepEqual(part('R1').card, { dx: 4, dy: -3 });
  assert.ok(C.undo()); assert.equal(part('R1').p.r, 1000); assert.deepEqual(part('R1').card, { dx: 4, dy: -3 }, 'an Undo past the pin keeps the card');
  assert.ok(C.redo()); assert.ok(C.redo()); assert.deepEqual(part('R1').card, { dx: 4, dy: -3 });
});

test('delete takes the card, Undo brings it back; copy and paste carry it; save and open keep it', () => {
  C.openDoc(DOC());
  pin('C1', { dx: -6, dy: 2, fold: true });
  C.select(['C1']);
  C.deleteSelection();
  assert.equal(part('C1'), undefined);
  assert.ok(C.undo());
  assert.deepEqual(part('C1').card, { dx: -6, dy: 2, fold: true });
  C.select(['C1']);
  C.copySelection();
  const ids = C.paste([20, 20]);
  const copy = C.doc.value.parts.find(p => p.type === 'cap' && p.id !== 'C1');
  assert.ok(ids.length && copy, 'pasted');
  assert.deepEqual(copy.card, { dx: -6, dy: 2, fold: true });
  const text = C.serialize(C.root.value, true);
  C.openDoc(DOC());
  assert.equal(part('C1').card, undefined);
  C.openDoc(JSON.parse(text));
  assert.deepEqual(part('C1').card, { dx: -6, dy: 2, fold: true });
});

test('the Inspector rows: capacitor energy ½·C·V² and the 555 Output state', () => {
  const cap = { id: 'C1', type: 'cap', pins: [[0, 0], [0, 4]], p: { c: 1e-6 } };
  const rows = R.deviceRows(cap, [3, 1], [0, 0]);
  assert.equal(rows.length, 1);
  assert.equal(rows[0].label, 'Energy');
  assert.ok(Math.abs(rows[0].value - 0.5 * 1e-6 * 4) < 1e-15, String(rows[0].value));
  assert.equal(rows[0].unit, 'J');
  const t = { id: 'U1', type: 'timer555', pins: Array.from({ length: 8 }, (_, k) => [k, 0]), p: {} };
  // gnd, trig, out, reset, ctrl, thr, dis, vcc
  assert.equal(R.deviceRows(t, [0, 2, 8.4, 9, 6, 2, 0, 9], Array(8).fill(0))[0].value, 'High');
  assert.equal(R.deviceRows(t, [0, 7, 0.1, 9, 6, 7, 0, 9], Array(8).fill(0))[0].value, 'Low');
  // against its own ground: OUT 5 V with GND at 4 V and VCC at 9 V (a 5 V supply) is High
  assert.equal(R.deviceRows(t, [4, 0, 5, 0, 0, 0, 0, 9], Array(8).fill(0))[0].value, 'Low');
  assert.equal(R.deviceRows(t, [4, 0, 7, 0, 0, 0, 0, 9], Array(8).fill(0))[0].value, 'High');
});

test('the card model: a note when there is no reading, the bypass note, name and value in the title', () => {
  const cap = { id: 'C1', type: 'cap', pins: [[0, 0], [0, 4]], p: { c: 1e-6 } };
  const m0 = P.cardModel(cap, null, false);
  assert.match(m0.note, /simulation|reading/);
  const byp = P.cardModel({ ...cap, bypass: 'open' }, null, false);
  assert.equal(byp.note, 'Not simulated · bypassed (open)');
  assert.match(byp.sub, /Capacitor/);
});

test('canPin: parts with two or more pins; a new card avoids the other cards', () => {
  assert.equal(P.canPin({ id: 'G1', type: 'gnd', pins: [[0, 0]] }), false);
  assert.equal(P.canPin({ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]] }), true);
  const geo = { parts: [], byId: new Map([['R1', { part: { id: 'R1' }, box: [0, -10, 80, 10] }]]) };
  const first = P.defaultCard(geo, 'R1', [], [100, 100]);
  assert.deepEqual(first, { dx: 4, dy: -1 }, 'right of the body, a grid above its top');
  // a card already right of R1: the new one goes elsewhere and does not overlap it
  const x = 40 + first.dx * 20, y = first.dy * 20;
  const second = P.defaultCard(geo, 'R1', [[x, y, x + 100, y + 100]], [100, 100]);
  assert.notDeepEqual(second, first);
  const sx = 40 + second.dx * 20, sy = second.dy * 20;
  const ov = Math.max(0, Math.min(sx + 100, x + 100) - Math.max(sx, x)) * Math.max(0, Math.min(sy + 100, y + 100) - Math.max(sy, y));
  assert.equal(ov, 0);
});
