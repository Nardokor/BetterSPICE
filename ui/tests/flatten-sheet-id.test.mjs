// A sheet id is a path element of every part, net and join name inside it ("S1/R1", "S1/X"). bs-engine's hier.rs
// refuses a sheet whose id holds a slash, colon or backslash (cb41c6140), but the app's flatten.ts, which builds what
// the app simulates, took it as it was: a sheet "S1/S2" at the root and sheet S2 inside S1 gave the same part names and
// joined their nets, so the window simulated another circuit than bspice. The app now leaves such a sheet out as the
// engine does (with a diagnostic), and the sheet op no longer creates one.
// Run: node --test ui/tests/flatten-sheet-id.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const F = await vite.ssrLoadModule('/src/editor/flatten.ts');
const D = await vite.ssrLoadModule('/src/editor/docops.ts');

const BS = String.fromCharCode(92); // a backslash
const inner = () => ({ bsc: 1, name: 'in', parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } }], wires: [], labels: [{ name: 'X', at: [0, 0] }], probes: [] });
const sheet = (id, doc) => ({ id, name: id, at: [0, 0], size: [8, 6], pins: [], doc });
const empty = () => ({ bsc: 1, name: 'top', parts: [], wires: [], labels: [], probes: [] });

test('a sheet id holding a slash is left out of the flat circuit, as bs-engine leaves it out', () => {
  const root = { ...empty(), sheets: [sheet('S1', { ...empty(), sheets: [sheet('S2', inner())] }), sheet('S1/S2', inner())] };
  const fl = F.flatten(root);
  const ids = fl.doc.parts.map(p => p.id);
  assert.equal(new Set(ids).size, ids.length, `two instances share part names: ${ids.join(', ')}`);
  assert.deepEqual(ids, ['S1/S2/R1'], 'only the real S2 inside S1 is simulated');
  assert.deepEqual(fl.refused, ['S1/S2']);
  // a colon or a backslash is refused the same way
  for (const id of ['S1:A', `S1${BS}A`]) assert.deepEqual(F.flatten({ ...empty(), sheets: [sheet(id, inner())] }).refused, [id]);
});

test('the sheet op refuses an id with a slash, colon or backslash', () => {
  for (const id of ['A/B', 'A:B', `A${BS}B`]) assert.throws(() => D.applyOp(empty(), { op: 'sheet', sheet: { id, name: 'M', at: [0, 0] } }), /slash, colon or backslash/, id);
  assert.equal(D.applyOp(empty(), { op: 'sheet', sheet: { id: 'S7', name: 'M', at: [0, 0] } }).doc.sheets[0].id, 'S7');
});
