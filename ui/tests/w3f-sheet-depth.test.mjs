// The window and bspice must simulate the same circuit. bs-engine's hier.rs flattens 16 levels of sheets inside sheets
// and refuses a sheet below that (E_MODEL "nested more than 16 levels deep"); the app's flatten.ts, which builds what
// the window simulates, had no limit, so a deeper tree ran in the window and was refused headless. flatten.ts now
// leaves such a sheet out as hier.rs does (with a diagnostic), and flatOffsets numbers the instance blocks as flatten
// does: it counted sheets flatten leaves out (an id with a slash, a sheet too deep), so every later sheet's
// diagnostics were drawn in another sheet's block.
// Run: node --test ui/tests/w3f-sheet-depth.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const F = await vite.ssrLoadModule('/src/editor/flatten.ts');

const doc = (sheets = []) => ({ bsc: 1, name: 'd', parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } }], wires: [], labels: [], probes: [], sheets });
const sheet = (id, d) => ({ id, name: id, at: [0, 0], size: [8, 6], pins: [], doc: d });
/** A chain of `n` sheets, each inside the one before (S1 at the root, S2 inside S1 ...). */
function chain(n) {
  let d = doc();
  for (let i = n; i >= 1; i--) d = doc([sheet('S' + i, d)]);
  return d;
}

test('16 levels of sheets are flattened and the 17th is left out, as bs-engine hier.rs does', () => {
  const ok = F.flatten(chain(16));
  assert.equal(ok.doc.parts.length, 17, 'the root and 16 nested sheets');
  assert.deepEqual(ok.deep ?? [], []);
  const fl = F.flatten(chain(17));
  const deepest = Array.from({ length: 17 }, (_, i) => 'S' + (i + 1)).join('/');
  assert.equal(fl.doc.parts.length, 17, `the 17th level is not simulated: ${fl.doc.parts.map(p => p.id).slice(-2).join(', ')}`);
  assert.ok(!fl.doc.parts.some(p => p.id.startsWith(deepest + '/')));
  assert.deepEqual(fl.deep, [deepest]);
});

test('flatOffsets numbers the instance blocks as flatten does', () => {
  for (const root of [
    doc([sheet('A/B', doc()), sheet('S2', doc())]), // a refused id before a real sheet
    { ...chain(17), sheets: [...chain(17).sheets, sheet('T', doc())] }, // a sheet too deep before a real one
  ]) {
    const want = F.flatten(root).offsets, got = F.flatOffsets(root);
    assert.deepEqual([...got.entries()].sort(), [...want.entries()].sort());
  }
});
