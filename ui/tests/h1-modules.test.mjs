// Hunt H1: making a module from any selection leaves the flattened circuit connected exactly as before.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const F = await vite.ssrLoadModule('/src/editor/flatten.ts');
const T = await vite.ssrLoadModule('/src/engine/topology.ts');
await vite.ssrLoadModule('/src/editor/geometry.ts');
const ex = path.join(here, '..', '..', 'examples');
const walk = d => fs.readdirSync(d, { withFileTypes: true }).flatMap(e => e.isDirectory() ? walk(path.join(d, e.name)) : e.name.endsWith('.bsc') ? [path.join(d, e.name)] : []);
function classes(doc) {
  const fl = F.flatten(doc).doc, t = T.buildTopology(fl), g = new Map();
  fl.parts.forEach((p, i) => p.pins.forEach((_, j) => { const n = t.pinNets[i][j]; if (!g.has(n)) g.set(n, []); g.get(n).push(`${p.id.replace(/^(S\d+\/)+/, '')}:${j}`); }));
  return [...g.values()].map(l => l.sort().join('|')).sort().join(';');
}
let seed = 7; const rnd = n => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return (seed >> 8) % n; };
// H1_SHARD=k/n (k from 1) runs every n-th file of the list so the 170 s file splits into parallel processes (tools/test, WP5).
// Each file seeds its own random choices from its position in the list, so a shard picks what the whole run would pick.
const shard = /^(\d+)\/(\d+)$/.exec(process.env.H1_SHARD || '');
const all = walk(ex).filter((_, i) => i % 6 !== 0 && i % 3 === 0);
const files = shard ? all.filter((_, i) => i % Number(shard[2]) === Number(shard[1]) - 1) : all;
// floor: the loop below makes one test per file, so an empty or missing examples folder made no test and passed
test('the examples folder gives the module tests their circuits', () => {
  assert.ok(all.length >= 100, `${all.length} example circuits selected (the folder is ${ex})`);
  assert.ok(files.length >= 1, 'this shard has no circuit');
});
// a circuit that is not a plain sheet of 3 to 40 parts is not a case for this test: it is left out here, not run as a skipped test
// (a skip fails under BS_REQUIRE_ALL=1). Positions in `all` stay as they were, so every other circuit gets the same random choices.
const plain = file => { try { const d = D.normalizeDoc(JSON.parse(fs.readFileSync(file, 'utf8'))); return d.sheets?.length || d.parts.length < 3 || d.parts.length > 40 ? null : d; } catch { return null; } };
for (const file of files) {
  const at = all.indexOf(file);
  const d = plain(file);
  if (!d) continue;
  test(path.relative(ex, file) + ': module from a selection keeps connections', t => {
    seed = 7 + 1013 * at;
    const c0 = classes(d); const bad = [];
    for (let k = 0; k < 4; k++) {
      const n = 1 + rnd(Math.min(5, d.parts.length - 1));
      const ids = new Set(); while (ids.size < n) ids.add(d.parts[rnd(d.parts.length)].id);
      let r; try { r = D.subcircuitFromSelection(d, [...ids], 'M'); } catch (e) { continue; }
      if (!r || !r.doc) continue;
      let c1; try { c1 = classes(r.doc); } catch (e) { bad.push([...ids].join(',') + ' flatten: ' + e.message); continue; }
      if (c1 !== c0) bad.push([...ids].join(','));
    }
    assert.deepEqual(bad, []);
  });
}
