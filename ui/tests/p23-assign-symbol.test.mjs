// P23 Real symbols from Assign model, and the resistors of a passive network in a generated box. Assigning a library model that has
// an LTspice symbol (LT5400-2, whose .asy is in LTspice's lib/sym) to a part already on the sheet gives the same symbol placing it
// from the library does (the Rust side that reads the .asy and parses the netlist: crates/bs-cli/src/model_symbol.rs tests and
// crates/bs-cli/tests/p23_symbols.rs). Run: node --test ui/tests/p23-assign-symbol.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
globalThis.window = globalThis;
const mkStore = () => { const m = new Map(); return { getItem: k => (m.has(k) ? m.get(k) : null), setItem: (k, v) => { m.set(k, String(v)); }, removeItem: k => { m.delete(k); }, get length() { return m.size; }, key: i => [...m.keys()][i] ?? null }; };
globalThis.localStorage = mkStore();
globalThis.sessionStorage = mkStore();
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const Cat = await vite.ssrLoadModule('/src/editor/symbols/catalog.ts');
const S = await vite.ssrLoadModule('/src/editor/symbols/index.ts');
const P = await vite.ssrLoadModule('/src/editor/symbols/pins.ts');
const L = await vite.ssrLoadModule('/src/editor/symbols/iclayout.ts');
const IC = await vite.ssrLoadModule('/src/editor/symbols/ic.ts');

const PINOUT = '1:l 2:l 3:l 4:l 5:r 6:r 7:r 8:r 9:b';
const zig = y => [[-0.5, y], [-0.375, y - 0.25], [-0.125, y + 0.25], [0.125, y - 0.25], [0.375, y + 0.25], [0.5, y]];
const left = [['1', -3], ['2', -1], ['3', 1], ['4', 3]], right = [['8', -3], ['7', -1], ['6', 1], ['5', 3]];
const SYM = {
  bssym: 1, id: 'ltspice-lt5400-2', name: 'LT5400-2', body: [-3, -4.5, 3, 4.5], title: null, pinNames: 'hidden',
  pins: [...left.map(([n, y]) => ({ name: n, number: n, at: [-3, y], side: 'l', length: 0 })), ...right.map(([n, y]) => ({ name: n, number: n, at: [3, y], side: 'r', length: 0 })), { name: '9', number: '9', at: [0, 5], side: 'b', length: 0 }],
  graphics: [{ kind: 'rect', at: [-3, -4.5], to: [3, 4.5] }, ...[-3, -1, 1, 3].map(y => ({ kind: 'polyline', pts: zig(y) }))],
};
const SYM_PINS = ['1', '2', '3', '4', '5', '6', '7', '8', '9'];

/** A sheet with two generic IC boxes X1 and X2 (an LT5400 pinout each) and a wire from pin 1 of X1. */
function sheet() {
  const local = Cat.CATALOG.subckt.pins(undefined, { ...Cat.CATALOG.subckt.params, pinout: PINOUT, title: 'X' });
  const at = (x, y) => local.map(p => [p[0] + x, p[1] + y]);
  const x1 = at(24, 16), x2 = at(60, 16);
  C.openDoc({ bsc: 1, name: 't', parts: [
    { id: 'X1', type: 'subckt', pins: x1, p: { pinout: PINOUT, title: 'X' } },
    { id: 'X2', type: 'subckt', pins: x2, p: { pinout: PINOUT, title: 'X' } }], wires: [[x1[0][0] - 6, x1[0][1], x1[0][0], x1[0][1]]], labels: [], probes: [] });
  return { x1, x2 };
}
const part = id => C.doc.value.parts.find(p => p.id === id);

test('Assign model puts the .asy symbol on a part already on the sheet, its pins at the symbol\'s points and its wire following pin 1', () => {
  const { x1 } = sheet();
  const before = part('X1').pins.map(p => [...p]);
  assert.equal(part('X1').symbol, undefined);
  const err = C.assignModel('X1', 'LT5400-2', { params: { pinout: PINOUT, title: 'LT5400-2', res: null }, symbol: { doc: SYM, symPins: SYM_PINS } });
  assert.equal(typeof err === 'string' || err === null, true);
  const X1 = part('X1');
  assert.equal(X1.symbol, 'ltspice-lt5400-2');
  assert.deepEqual(X1.symPins, SYM_PINS);
  assert.ok(C.doc.value.symbols?.['ltspice-lt5400-2'], 'the file carries the symbol');
  // the pins moved to the symbol's points: pin 1 upper left of the body, pin 5 lower right, the pad below, all on the grid
  const [cx, cy] = [X1.pins[8][0], X1.pins[8][1] - 5];
  assert.deepEqual(X1.pins[0], [cx - 3, cy - 3]);
  assert.deepEqual(X1.pins[4], [cx + 3, cy + 3]);
  assert.ok(X1.pins.every(p => Number.isInteger(p[0]) && Number.isInteger(p[1])));
  assert.notDeepEqual(X1.pins, before, 'a generated box is not the LTspice symbol');
  // the wire that ended on old pin 1 ends on the new pin 1
  const w = C.doc.value.wires.map(x => (Array.isArray(x) ? x : [x.a?.[0], x.a?.[1], x.b?.[0], x.b?.[1]]));
  assert.ok(w.some(s => (s[2] === X1.pins[0][0] && s[3] === X1.pins[0][1]) || (s[0] === X1.pins[0][0] && s[1] === X1.pins[0][1])), `a wire on the new pin 1 ${X1.pins[0]}: ${JSON.stringify(w)}`);
  assert.deepEqual(x1.length, 9);
});

test('a second part of the same model shares the symbol, and assigning a model without one gives the generated box back', () => {
  sheet();
  C.assignModel('X1', 'LT5400-2', { params: { res: null }, symbol: { doc: SYM, symPins: SYM_PINS } });
  C.assignModel('X2', 'LT5400-2', { params: { res: null }, symbol: { doc: SYM, symPins: SYM_PINS } });
  assert.equal(part('X1').symbol, 'ltspice-lt5400-2');
  assert.equal(part('X2').symbol, 'ltspice-lt5400-2', 'one symbol for both parts');
  // a model with no symbol file: the generated box again, with the resistors of its network
  C.assignModel('X1', 'RNET8', { params: { pinout: PINOUT, title: 'RNET8', res: '1-8 2-7 3-6 4-5' }, symbol: null });
  const X1 = part('X1');
  assert.equal(X1.symbol, undefined);
  assert.equal(X1.p.res, '1-8 2-7 3-6 4-5');
  const local = Cat.CATALOG.subckt.pins(undefined, { ...Cat.CATALOG.subckt.params, ...X1.p });
  assert.ok(Cat.fitOrient(local, X1.pins), 'the pins are the generated box\'s again');
});

test('a generated box draws the internal resistors of a passive network, each level, partners on one row', () => {
  const p = { pinout: PINOUT, title: 'LT5400-2', res: '1-8 2-7 3-6 4-5' };
  const spec = Cat.CATALOG.subckt.ic(undefined, { ...Cat.CATALOG.subckt.params, ...p });
  assert.deepEqual(spec.res, [[0, 7], [1, 6], [2, 5], [3, 4]]);
  const lay = L.icLayout(spec);
  // pin 8 sits on the row of pin 1, pin 5 on the row of pin 4
  for (const [a, b] of spec.res) assert.equal(lay.pins[a][1], lay.pins[b][1], `pins ${a + 1} and ${b + 1} share a row`);
  const rows = IC.resRows(lay);
  assert.equal(rows.length, 4, 'four resistors drawn');
  assert.deepEqual(rows.map(r => r.y).sort((a, b) => a - b), [-60, -20, 20, 60]);
  assert.ok(rows.every(r => r.x1 - r.x0 >= 24), 'room for the zigzag between the pin names');
  // without `res` nothing changes: the same pin points as before
  const plain = L.icLayout(Cat.CATALOG.subckt.ic(undefined, { ...Cat.CATALOG.subckt.params, pinout: PINOUT, title: 'LT5400-2' }));
  assert.deepEqual(plain.pins.slice(0, 4), lay.pins.slice(0, 4));
  assert.deepEqual(L.parseRes('1-8 x 2-2 0-3 9-10', 9), [[0, 7]], 'a bad pair is left out');
  assert.deepEqual(L.alignRows([0, 1], [2, 3], []), [2, 3]);
});
