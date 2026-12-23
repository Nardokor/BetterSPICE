// Four quarter turns of a whole selection put every part, wire and label back where it was (a turn about a rounded
// centre walked a selection with text boxes, whose corners sit off the grid, about 2 grid units each round).
// Run: node --test ui/tests/turn-four.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { applyOp, normalizeDoc, normalizeWires, elementIds } = await vite.ssrLoadModule('/src/editor/docops.ts');

const ex = path.join(here, '..', '..', 'examples');
const files = ['basics/voltage-divider.bsc', 'basics/rc-charge.bsc', 'power-and-drives/stepper-uln2003.bsc', 'audio/class-d-amplifier-half-bridge.bsc', 'oscillators/555-astable.bsc'];
const shape = d => JSON.stringify({ parts: d.parts.map(p => [p.id, p.pins]), wires: [...d.wires].map(w => JSON.stringify(w)).sort(), labels: d.labels.map(l => l.at) });

for (const f of files) {
  test(`four turns of everything in ${f} are the identity`, () => {
    let d = normalizeDoc(JSON.parse(fs.readFileSync(path.join(ex, f), 'utf8')));
    // a load keeps the wire pieces as saved (BRK-05); turning tidies them like any edit, so start from the tidied wires
    d = { ...d, wires: normalizeWires(d) };
    const before = shape(d);
    for (let k = 0; k < 4; k++) d = applyOp(d, { op: 'rotate', ids: elementIds(d), dir: 1 }).doc;
    assert.equal(shape(d), before);
  });
}
