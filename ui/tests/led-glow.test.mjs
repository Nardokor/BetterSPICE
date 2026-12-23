// An LED's glow follows its current: visible when dim, a solid lit body with a pale core and a wide halo at full current.
// Run: node --test ui/tests/led-glow.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { semis } = await vite.ssrLoadModule('/src/editor/symbols/semis.ts');

/** Record the glow fills the LED draws at current i: [{glow, color, r?}] (circles carry their radius). */
function glows(i, color = 'red', rated) {
  const out = []; let r = null;
  const pen = new Proxy({}, {
    get: (_, k) => k === 'circle' ? (_x, _y, rad) => { r = rad; }
      : k === 'begin' ? () => { r = null; }
        : k === 'fill' ? s => { if (s && typeof s === 'object' && 'glow' in s) out.push({ ...s, r }); }
          : () => {},
  });
  semis.led.draw(pen, { type: 'led', p: { color }, len: 40, pins: [[-20, 0], [20, 0]], live: { i }, ...(rated ? { rated } : {}) });
  return out;
}
const body = g => g.filter(x => x.r === null && x.color !== 'white');
const halo = g => g.filter(x => x.r !== null);

test('an unlit LED draws no glow', () => {
  assert.equal(glows(0).length, 0);
  assert.equal(glows(1e-6).length, 0);
});

test('a dim LED (0.5 mA) still shows: body at least 40 % lit and a halo', () => {
  const g = glows(0.0005);
  assert.ok(body(g)[0].glow >= 0.4, `body ${body(g)[0].glow}`);
  assert.ok(halo(g).length > 0);
});

test('brightness rises with current and is full at 15 mA and above', () => {
  const cur = [0.0005, 0.001, 0.003, 0.008, 0.015];
  const b = cur.map(i => body(glows(i))[0].glow);
  for (let k = 1; k < b.length; k++) assert.ok(b[k] > b[k - 1], `body ${b}`);
  assert.equal(b.at(-1), 1);
  assert.deepEqual(glows(0.02), glows(0.015));
  const reach = cur.map(i => Math.max(...halo(glows(i)).map(x => x.r)));
  for (let k = 1; k < reach.length; k++) assert.ok(reach[k] > reach[k - 1], `halo ${reach}`);
});

test('a bright LED gets a pale core, a dim one does not', () => {
  assert.ok(glows(0.015).some(x => x.color === 'white' && x.glow > 0.5));
  assert.ok(!glows(0.002).some(x => x.color === 'white'));
});

test('the halo and the body reach full at the own rated current of the LED, not at 15 mA (HB)', () => {
  // a 350 mA power LED at 15 mA is dim, at its rating it is full; an indicator LED rated 20 mA is full at 20 mA
  const at = (i, r) => body(glows(i, 'red', r))[0].glow;
  assert.ok(at(0.015, 0.35) < 0.6, `body ${at(0.015, 0.35)}`);
  assert.equal(at(0.35, 0.35), 1);
  assert.equal(at(0.02, 0.02), 1);
  assert.ok(at(0.015, 0.02) < 1);
  const reach = (i, r) => Math.max(...halo(glows(i, 'red', r)).map(x => x.r));
  assert.ok(reach(0.015, 0.35) < reach(0.35, 0.35));
  // no rating: the old 15 mA
  assert.deepEqual(glows(0.01, 'red', undefined), glows(0.01, 'red', 0.015));
});
