// A net label's flag side follows a turn or a mirror of the selection (BE-02); a move leaves it.
// Run: node --test ui/tests/label-turn.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { applyOp, labelId, normalizeDoc } = await vite.ssrLoadModule('/src/editor/docops.ts');

const base = dir => normalizeDoc({ bsc: 1, name: 't', sim: {}, parts: [], wires: [[10, 10, 20, 10]], labels: [{ name: 'A', at: [10, 10], dir, dirHand: true }], probes: [] });
const sideAfter = (op, dir) => {
  const d = base(dir), id = labelId(d.labels[0]);
  const r = applyOp(d, { ...op, ids: [id] });
  return r.doc.labels[0].dir;
};

test('a quarter turn turns the flag with it', () => {
  assert.equal(sideAfter({ op: 'rotate', dir: 1 }, 'r'), 'd');
  assert.equal(sideAfter({ op: 'rotate', dir: 1 }, 'd'), 'l');
  assert.equal(sideAfter({ op: 'rotate', dir: 1 }, 'l'), 'u');
  assert.equal(sideAfter({ op: 'rotate', dir: -1 }, 'r'), 'u');
});
test('a mirror flips a flag that points along the mirror, not one across it', () => {
  const m = dir => sideAfter({ op: 'mirror' }, dir);
  const got = ['r', 'l', 'u', 'd'].map(m);
  // the mirror is about a vertical axis (x flips) or a horizontal one: exactly one pair swaps
  assert.ok(got.join() === 'l,r,u,d' || got.join() === 'r,l,d,u', got.join());
});
test('a move leaves the flag alone', () => {
  assert.equal(sideAfter({ op: 'move', dx: 3, dy: 2 }, 'l'), 'l');
});
