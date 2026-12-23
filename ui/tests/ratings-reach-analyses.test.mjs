// Derating and the failure estimate read the parts' ratings (prated, vrated...). The analysis document leaves them out
// (flatten.ts withoutNotes), so the app puts them back from the circuit before it runs either one. 1.2.0 shipped without
// that for Derating (every part read "no rating") and without it for any circuit with sheets (both analyses).
// These run the real document path on the shipped example, the same circuit inside a sheet, and every shipped example.
// Run: node --test ui/tests/ratings-reach-analyses.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const F = await vite.ssrLoadModule('/src/editor/flatten.ts');
const { derateDoc } = await vite.ssrLoadModule('/src/panels/derate/derate.ts');
const { withRatings } = await vite.ssrLoadModule('/src/panels/analysis/failure.ts');
const { RATING_KEYS } = await vite.ssrLoadModule('/src/editor/rating.ts');

const EX = path.join(here, '..', '..', 'examples');
const read = f => JSON.parse(fs.readFileSync(f, 'utf8'));
const rated = p => RATING_KEYS.some(k => k !== 'pkg' && k in p);
// what the app does (shell/adapters.ts analysisDoc + ratingSource)
const engineDoc = r => F.hasSheets(r) ? F.flatten(r).doc : F.withAuxLabels(r);
const source = r => F.hasSheets(r) ? F.flatten(r, true).doc : r;
const inSheet = d => ({ bsc: 1, name: 'top', parts: [], wires: [], labels: [], probes: [], sim: d.sim,
  sheets: [{ id: 'S1', name: 'S1', at: [0, 0], size: [8, 6], pins: [], doc: d }] });

/** Every rated part of `root` has all its ratings in `doc`, under the analysis document's part names. */
function keepsRatings(root, doc, where) {
  const flat = source(root), names = new Set(doc.parts.map(p => p.id));
  const want = flat.parts.filter(rated);
  assert.ok(want.length, `${where}: no rated part`);
  for (const p of want) {
    assert.ok(names.has(p.id), `${where}: ${p.id} is in the analysis document`);
    const got = doc.parts.find(q => q.id === p.id);
    for (const k of RATING_KEYS) if (k in p) assert.deepEqual(got[k], p[k], `${where}: ${p.id}.${k}`);
  }
}

const shunt = read(path.join(EX, 'power-management', 'high-side-shunt-failure-estimate.bsc'));

test('the analysis document leaves the ratings out (why they are put back)', () => {
  assert.ok(!engineDoc(shunt).parts.some(rated));
  assert.ok(!engineDoc(inSheet(shunt)).parts.some(rated));
});

for (const [name, root] of [['flat', shunt], ['inside a sheet', inSheet(shunt)]]) {
  test(`derating keeps the ratings, ${name}`, () => {
    const doc = derateDoc(engineDoc(root), source(root), 55);
    keepsRatings(root, doc, name);
    assert.equal(doc.sim.temp, 55);
  });
  test(`the failure estimate keeps the ratings, ${name}`, () => {
    keepsRatings(root, withRatings(engineDoc(root), source(root)), name);
  });
}

test('every shipped example with rated parts keeps them, flat and inside a sheet', () => {
  const files = fs.readdirSync(EX, { recursive: true }).filter(f => f.endsWith('.bsc'));
  let n = 0;
  for (const f of files) {
    let root;
    try { root = read(path.join(EX, f)); } catch { continue; }
    if (!Array.isArray(root.parts) || !source(root).parts.some(rated)) continue;
    n++;
    for (const [name, r] of [['flat', root], ['in a sheet', F.hasSheets(root) ? null : inSheet(root)]]) {
      if (!r) continue;
      keepsRatings(r, derateDoc(engineDoc(r), source(r)), `${f} ${name}`);
      keepsRatings(r, withRatings(engineDoc(r), source(r)), `${f} ${name}`);
    }
  }
  assert.ok(n >= 1, 'no shipped example has rated parts');
});
