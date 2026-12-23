// Copy / paste / duplicate keeps the turn of a power or ground flag (rot, mirror): before, a pasted rotated flag came back upright.
// Run: node --test ui/tests/clip-flag-turn.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
test('a pasted power flag keeps its rot and mirror', () => {
  let d = D.normalizeDoc({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });
  d = D.applyOp(d, { op: 'power', net: 'VCC', at: [10, 10] }).doc;
  d = D.applyOp(d, { op: 'rotate', ids: [D.powerId(d.power[0])], dir: 1 }).doc;
  d = D.applyOp(d, { op: 'mirror', ids: [D.powerId(d.power[0])] }).doc;
  const src = d.power[0];
  assert.ok((src.rot ?? 0) !== 0 || src.mirror, 'the source flag is turned: ' + JSON.stringify(src));
  const { ops } = D.cloneOps(d, { parts: [], wires: [], labels: [], power: [src] }, 20, 0);
  let e = d; for (const o of ops) e = D.applyOp(e, o).doc;
  const copy = e.power.find(p => p.at[0] === 30);
  assert.equal(copy.rot, src.rot); assert.equal(copy.mirror, src.mirror);
});
