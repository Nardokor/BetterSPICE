// Hunt H1: a global label joins nets across the root and a module (docs/USER_GUIDE.md sheets / global labels); a net label with the same name does not.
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
const T = await vite.ssrLoadModule('/src/engine/topology.ts');
await vite.ssrLoadModule('/src/editor/geometry.ts');
function same(doc, a, b) {
  const fl = F.flatten(doc).doc, t = T.buildTopology(fl);
  const ia = fl.parts.findIndex(p => p.id.endsWith(a.id)), ib = fl.parts.findIndex(p => p.id.endsWith(b.id));
  return t.pinNets[ia][a.pin] === t.pinNets[ib][b.pin];
}
const child = (lab) => ({ bsc: 1, name: 'child', parts: [{ id: 'R2', type: 'res', pins: [[4, 4], [8, 4]], p: { r: 1000 } }], wires: [], labels: [], globals: lab === 'global' ? [{ name: 'SIG', at: [4, 4] }] : [], ...(lab === 'label' ? { labels: [{ name: 'SIG', at: [4, 4] }] } : {}), probes: [] });
for (const lab of ['global', 'label']) {
  test(`${lab} SIG in a module vs a global SIG in the root`, () => {
    const d = D.normalizeDoc({ bsc: 1, name: 'root', parts: [{ id: 'R1', type: 'res', pins: [[4, 4], [8, 4]], p: { r: 1000 } }], wires: [], labels: [], globals: [{ name: 'SIG', at: [4, 4] }],
      sheets: [{ id: 'S1', name: 'M', at: [20, 4], size: [8, 6], pins: [], doc: child(lab) }], probes: [] });
    const joined = same(d, { id: 'R1', pin: 0 }, { id: 'R2', pin: 0 });
    assert.equal(joined, lab === 'global');
  });
}
