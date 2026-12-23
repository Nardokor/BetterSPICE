// Moving a net label leaves every other label's flag where it is, and reopening the file shows the same.
// Run: node --test ui/tests/net-label-pin.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

// the editor sources need vite (import.meta.glob, syntax plain node cannot strip)
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { buildGeometry } = await vite.ssrLoadModule('/src/editor/geometry.ts');
const { applyOp, labelId, normalizeDoc, pinLabelDirs } = await vite.ssrLoadModule('/src/editor/docops.ts');

const measure = (t, _w, size) => t.length * size * 0.55;
const dirsOf = doc => new Map(buildGeometry(doc, measure).netLabels.map(n => [n.id, n.dir]));
const G = (x, y) => [x, y];
/** One move through the path the editor takes, with or without fixing the sides. */
function moved(doc, id, pin) {
  const d = applyOp(doc, { op: 'move', ids: [id], dx: 4, dy: 2 }).doc;
  return pin ? pinLabelDirs(doc, d, dirsOf(doc)) : d;
}

// labels side by side along a wire, close enough that each one's side depends on its neighbours
const crowded = () => normalizeDoc({
  bsc: 1, name: 'crowded', sim: { dt: 1e-6, speed: 1e-3, vRange: 10 }, probes: [], parts: [],
  wires: [[0, 0, 40, 0]],
  labels: [{ name: 'A_LONG_NET', at: G(2, 0) }, { name: 'B_LONG_NET', at: G(4, 0) }, { name: 'C_LONG_NET', at: G(6, 0) }, { name: 'D_LONG_NET', at: G(8, 0) }, { name: 'E_LONG_NET', at: G(10, 0) }],
});

test('moving any one label leaves all the others on their side', () => {
  const doc = crowded(), before = dirsOf(doc);
  for (const l of doc.labels) {
    const after = dirsOf(moved(doc, labelId(l), true));
    for (const o of doc.labels) if (o !== l) assert.equal(after.get(labelId(o)), before.get(labelId(o)), `${o.name} after moving ${l.name}`);
  }
});

test('further moves, and the saved file reopened, keep them too', () => {
  const doc = crowded(), before = dirsOf(doc);
  const one = moved(doc, labelId(doc.labels[0]), true);
  const two = moved(one, labelId(one.labels[2]), true);
  const shown = dirsOf(two);
  for (const i of [1, 3, 4]) assert.equal(shown.get(labelId(two.labels[i])), before.get(labelId(doc.labels[i])));
  assert.deepEqual([...dirsOf(normalizeDoc(JSON.parse(JSON.stringify(two))))], [...shown]);
});

test('the moved label chooses its side again, and carries no stale one', () => {
  const doc = crowded();
  const one = moved(doc, labelId(doc.labels[1]), true);
  assert.equal(one.labels[1].dir, undefined);
  const two = moved(one, labelId(one.labels[0]), true);
  assert.equal(two.labels[0].dir, undefined);
  assert.ok(two.labels[1].dir);
});

test('a fixed label stays on its side whatever else changes, also with a wire along its flag', () => {
  const doc = normalizeDoc({ bsc: 1, name: 'w', sim: { dt: 1e-6, speed: 1e-3, vRange: 10 }, probes: [], parts: [], wires: [], labels: [{ name: 'N', at: G(0, 0), dir: 'r' }] });
  assert.equal(dirsOf(doc).get('l:N@0,0'), 'r');
  assert.equal(dirsOf({ ...doc, wires: [[0, 0, 8, 0]] }).get('l:N@0,0'), 'r');
});

test('rotating by hand: the side is stored, kept through a move, and touches no other label', () => {
  const doc = crowded(), id = labelId(doc.labels[2]);
  const before = dirsOf(doc);
  const pin = pinLabelDirs(doc, doc, before);
  const r = applyOp(pin, { op: 'set', id, key: 'dir', value: 'u' }).doc;
  assert.equal(dirsOf(r).get(id), 'u');
  for (const o of doc.labels) if (labelId(o) !== id) assert.equal(dirsOf(r).get(labelId(o)), before.get(labelId(o)));
  const m = moved(r, id, true);
  assert.equal(m.labels[2].dir, 'u');
  assert.equal(dirsOf(m).get(labelId(m.labels[2])), 'u');
  assert.deepEqual([...dirsOf(normalizeDoc(JSON.parse(JSON.stringify(m))))], [...dirsOf(m)]);
  assert.throws(() => { const x = applyOp(pin, { op: 'set', id, key: 'dir', value: 'x' }); if (x.doc.labels[2].dir === 'x') return; throw new Error('refused'); });
});

test('every example: moving a label leaves the others put', () => {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../examples');
  const files = fs.readdirSync(root, { recursive: true }).map(String).filter(f => f.endsWith('.bsc'));
  let moves = 0, flips = 0, oldFlips = 0;
  for (const f of files) {
    const doc = normalizeDoc(JSON.parse(fs.readFileSync(path.join(root, f), 'utf8')));
    if (doc.labels.length < 2) continue;
    const before = dirsOf(doc);
    for (const l of doc.labels.slice(0, 3)) {
      const id = labelId(l);
      const count = next => { const a = dirsOf(next); return doc.labels.filter(o => labelId(o) !== id && a.get(labelId(o)) !== before.get(labelId(o))).length; };
      moves++;
      oldFlips += count(moved(doc, id, false));
      flips += count(moved(doc, id, true));
    }
  }
  console.log(`${moves} moves: ${oldFlips} other labels flipped before, ${flips} now`);
  assert.ok(moves > 100);
  assert.ok(oldFlips > 0, 'the sweep no longer shows the old behaviour');
  assert.equal(flips, 0);
});
