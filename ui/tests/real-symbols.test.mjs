// P13 Real part symbols. A library part is drawn with its model's own pin names, never a numbered box, and a pin the model leaves
// unconnected (NC) is left out of the drawing; a part with an LTspice symbol takes that symbol with the pins where the .asy has
// them; and a circuit saved before this keeps every pin point of its generic IC boxes. (The .asy reading is tested in Rust:
// crates/bs-import/tests/modelsym.rs.) Run: node --test ui/tests/real-symbols.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const R = await vite.ssrLoadModule('/src/panels/library/pinroles.ts');
const L = await vite.ssrLoadModule('/src/editor/symbols/iclayout.ts');
const P = await vite.ssrLoadModule('/src/editor/symbols/pins.ts');
const S = await vite.ssrLoadModule('/src/editor/symbols/index.ts');
const C = await vite.ssrLoadModule('/src/editor/symbols/catalog.ts');
const IC = await vite.ssrLoadModule('/src/editor/symbols/ic.ts');

const LDO = ['VIN', 'NC', 'VOUT', 'GND', 'EN', 'NC_2'];

test('generated symbol: names from the model, supply top, ground bottom, input left, output right, NC left out', () => {
  const pinout = R.icPinout(['VIN', 'NC', 'VOUT', 'GND', 'EN', 'NC']);
  const spec = { title: 'AP2112K-3.3', pins: P.pt(pinout) };
  assert.deepEqual(spec.pins.map(p => p.name), LDO, 'pin order and names are the model\'s');
  const side = Object.fromEntries(spec.pins.map(p => [p.name, p.side]));
  assert.deepEqual(side, { VIN: 't', NC: 'n', VOUT: 'r', GND: 'b', EN: 'l', NC_2: 'n' });
  assert.ok(spec.pins.every(p => !/^\d+:/.test(p.name + ':')), 'no numbered pins when the model names them');
  const lay = L.icLayout(spec);
  // every pin has its own whole grid point; the ones left out sit inside the box and have no name or lead
  const keys = lay.pins.map(p => p.join(','));
  assert.equal(new Set(keys).size, keys.length, 'no two pins share a point');
  assert.ok(lay.pins.every(p => Number.isInteger(p[0]) && Number.isInteger(p[1])));
  const [x0, y0, x1, y1] = lay.box;
  for (const k of [1, 5]) { const [x, y] = [lay.pins[k][0] * 20, lay.pins[k][1] * 20]; assert.ok(x > x0 && x < x1 && y > y0 && y < y1, 'left-out pin inside the box'); assert.equal(lay.labels[k].text, ''); }
  assert.ok(lay.pins[0][1] < 0 && lay.pins[3][1] > 0 && lay.pins[2][0] > 0 && lay.pins[4][0] < 0, 'top, bottom, right, left');
  // the lead list (what is drawn from the pin to the box) leaves the NC pins out
  const st = { type: 'subckt', p: { pinout, title: 'AP2112K-3.3' }, len: 0, pins: lay.pins.map(p => [p[0] * 20, p[1] * 20]) };
  assert.deepEqual(IC.icSymbol.leads(st).map(l => l.pin), [0, 2, 3, 4]);
});

test('a numbered box is only for a model whose pins are numbers', () => {
  assert.equal(R.icPinout(['1', '2', '3']), '1:l 2:l 3:l');
  assert.notEqual(R.icPinout(['IN', 'OUT', 'GND']), '1:l 2:l 3:l');
});

test('a part with an LTspice symbol takes its pins from the symbol, in the model\'s pin order', () => {
  const zig = y => [[-0.5, y], [-0.375, y - 0.25], [-0.125, y + 0.25], [0.125, y - 0.25], [0.375, y + 0.25], [0.5, y]];
  const left = [['1', -3], ['2', -1], ['3', 1], ['4', 3]], right = [['8', -3], ['7', -1], ['6', 1], ['5', 3]];
  const sym = {
    bssym: 1, id: 'ltspice-lt5400', name: 'LT5400', body: [-3, -4.5, 3, 4.5], title: null, pinNames: 'hidden',
    pins: [...left.map(([n, y]) => ({ name: n, number: n, at: [-3, y], side: 'l', length: 0 })), ...right.map(([n, y]) => ({ name: n, number: n, at: [3, y], side: 'r', length: 0 })), { name: '9', number: '9', at: [0, 5], side: 'b', length: 0 }],
    graphics: [{ kind: 'rect', at: [-3, -4.5], to: [3, 4.5] }, ...[-3, -1, 1, 3].map(y => ({ kind: 'polyline', pts: zig(y) }))],
  };
  S.registerSymbol(sym, true);
  const part = { type: 'subckt', symbol: 'ltspice-lt5400', symPins: ['1', '2', '3', '4', '5', '6', '7', '8', '9'], p: { pinout: '1:l 2:l 3:l 4:l 5:r 6:r 7:r 8:r 9:b', title: 'LT5400-1' } };
  const pins = S.placePartPins(part, [24, 16]);
  assert.equal(pins.length, 9);
  // device pin k (the .subckt node k + 1) is symbol pin k + 1: pin 5 is the lower right one, the pad is below the body
  assert.deepEqual(pins[0], [21, 13]);
  assert.deepEqual(pins[3], [21, 19]);
  assert.deepEqual(pins[4], [27, 19]);
  assert.deepEqual(pins[7], [27, 13]);
  assert.deepEqual(pins[8], [24, 21]);
  assert.ok(pins.every(p => Number.isInteger(p[0]) && Number.isInteger(p[1])), 'pin points stay on the grid');
});

test('circuits saved before keep every pin point of their IC boxes', () => {
  const dir = new URL('../../examples/vendor-chip-regulators/', import.meta.url);
  const files = fs.readdirSync(dir).filter(f => f.endsWith('.bsc'));
  let boxes = 0;
  for (const f of files) {
    const d = JSON.parse(fs.readFileSync(new URL(f, dir), 'utf8'));
    for (const p of d.parts) {
      if (p.type !== 'subckt' || p.symbol || typeof p.p?.pinout !== 'string') continue;
      boxes++;
      const local = C.CATALOG.subckt.pins(p.variant, { ...C.CATALOG.subckt.params, ...p.p });
      assert.ok(C.fitOrient(local, p.pins), `${f} ${p.id}: the saved pins still fit the layout of "${p.p.pinout}"`);
    }
  }
  assert.ok(boxes >= 8, `found ${boxes} IC boxes in the examples`);
});
