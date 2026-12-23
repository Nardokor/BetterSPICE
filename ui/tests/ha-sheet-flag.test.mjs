// Hunt HA: a power flag with a voltage inside a child sheet drives its (global) net after flattening, also when the sheet is
// placed twice, and the flag in the child and one in the parent that name the same net with another voltage conflict.
// Run: node --test ui/tests/ha-sheet-flag.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const F = await vite.ssrLoadModule('/src/editor/flatten.ts');
const P = await vite.ssrLoadModule('/src/engine/powerSource.ts');
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
await vite.ssrLoadModule('/src/editor/geometry.ts');

const child = (v) => D.normalizeDoc({ bsc: 1, name: 'C', sim: {}, parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } }, { id: 'G1', type: 'gnd', pins: [[4, 0]] }], wires: [], labels: [], probes: [], power: [{ net: 'VCC', at: [0, 0], v }] });
const root = (sheets, power = []) => D.normalizeDoc({ bsc: 1, name: 'R', sim: {}, parts: [], wires: [], labels: [], probes: [], power, sheets });
const sh = (id, at, doc) => ({ id, name: id, at, size: [8, 6], pins: [], doc });

test('a source flag in a child sheet is a source after flattening', () => {
  const fl = F.flatten(root([sh('S1', [0, 0], child(5))])).doc;
  assert.equal(fl.power.length, 1);
  assert.equal(P.powerFlagVoltage(fl.power[0]), 5);
  const e = new JsEngine();
  assert.deepEqual(e.load(fl).filter(x => x.severity === 'error'), []);
  e.advance(1e-3, 2000);
  const f = e.frame();
  const k = [...f.netOfPoint.keys()][0];
  const vmax = Math.max(...f.nodeV);
  assert.ok(Math.abs(vmax - 5) < 1e-6, 'max node voltage ' + vmax);
});

test('the same sheet twice: one source per net, no conflict', () => {
  const fl = F.flatten(root([sh('S1', [0, 0], child(5)), sh('S2', [20, 0], child(5))])).doc;
  assert.equal(P.powerConflicts(fl).length, 0);
  const e = new JsEngine();
  assert.deepEqual(e.load(fl).filter(x => x.severity === 'error'), []);
});

test('a child flag and a parent flag of the same net with two voltages conflict', () => {
  const fl = F.flatten(root([sh('S1', [0, 0], child(5))], [{ net: 'VCC', at: [40, 40], v: 3.3 }])).doc;
  assert.equal(P.powerConflicts(fl).length, 1);
  const e = new JsEngine();
  assert.ok(e.load(fl).some(x => x.severity === 'error'));
});
