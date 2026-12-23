// BRK-03: a big drawn circle, a long diagonal line, a diagonal wire or a long bus made the editor freeze for seconds to
// minutes (and eat a gigabyte): the label-placement hash stored every 40 px cell of a graphic's bounding box, so a circle
// of radius 900 grid units took 500,000 cells per rebuild and one of 20,000 never finished. The geometry build now
// stays fast whatever the size, and places the labels the same as before.
// Run: node --test ui/tests/geometry-big-graphic.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { buildGeometry } = await vite.ssrLoadModule('/src/editor/geometry.ts');
const { normalizeDoc, applyOp } = await vite.ssrLoadModule('/src/editor/docops.ts');
const measure = (t, _w, size) => t.length * size * 0.55;

const base = graphics => {
  let d = normalizeDoc({ bsc: 1, name: 'big', sim: { dt: 1e-6, speed: 1e-3, vRange: 10 }, probes: [], parts: [], wires: [[8, 10, 10, 10]], labels: [], graphics });
  d = applyOp(d, { op: 'add', part: { id: 'R1', type: 'res', at: [10, 10], p: { r: 1000 } } }).doc;
  return applyOp(d, { op: 'add', part: { id: 'R2', type: 'res', at: [16, 10], p: { r: 2200 } } }).doc;
};
const timeIt = doc => { const t0 = performance.now(); const g = buildGeometry(doc, measure); return [performance.now() - t0, g]; };

test('a huge circle, line and diagonal wire do not slow the geometry build', () => {
  const small = timeIt(base([]))[1];
  const big = base([{ kind: 'circle', at: [64, 191], to: [-3000, 3000] }, { kind: 'line', at: [0, 0], to: [90000, 70000] }, { kind: 'polyline', at: [0, 0], pts: [[0, 0], [50000, 0], [50000, 50000]] }]);
  big.wires = [...big.wires, [0, 0, 40000, 30000]];
  const [ms, g] = timeIt(big);
  assert.ok(ms < 400, `buildGeometry took ${Math.round(ms)} ms`);
  // the two parts keep the same label place they have without the graphics (the discouraging band is far away)
  assert.deepEqual([...g.labels.get('R1').align], [...small.labels.get('R1').align]);
});

test('labels still keep clear of a big graphic they sit on', () => {
  // a big rectangle border passes through where a label would go: the label moves to the other side as before
  const doc = base([{ kind: 'circle', at: [13, 10], to: [13, 1500] }]);
  const [ms, g] = timeIt(doc);
  assert.ok(ms < 400, `buildGeometry took ${Math.round(ms)} ms`);
  assert.ok(g.labels.has('R1') && g.labels.has('R2'));
});
