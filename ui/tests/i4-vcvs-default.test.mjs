// A controlled source (E, G, H, F) added or placed without a variant is the plain one-control source with the usual four
// pins and its gain (USER_GUIDE "POLY sources": one control uses the usual four pins, two to four controls use the
// variants poly2 to poly4). Before the fix the first catalog variant was taken, so an agent `add` of a vcvs and the
// Library tile "VCVS (E)" gave a 2-control POLY source with six pins and coefficients "0 0 0 0 1".
// Run: node --test ui/tests/i4-vcvs-default.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const S = await vite.ssrLoadModule('/src/editor/symbols/catalog.ts');

const KINDS = { vcvs: 'gain', vccs: 'gm', ccvs: 'rt', cccs: 'gain' };

test('an add op of a controlled source without a variant stores the plain four-pin source', () => {
  for (const [type, key] of Object.entries(KINDS)) {
    const r = D.applyOp(D.emptyDoc(), { op: 'add', part: { type, id: 'X1', at: [40, 40] } });
    const p = r.doc.parts.find(q => q.id === 'X1');
    assert.ok(p, `${type} added`);
    assert.equal(p.variant, undefined, `${type}: no POLY variant`);
    assert.equal(p.pins.length, 4, `${type}: four pins`);
    assert.equal(p.p?.poly, undefined, `${type}: no POLY coefficients`);
    assert.ok(p.p?.[key] !== undefined, `${type}: keeps its ${key}`);
  }
});

test('placing a controlled source (key, Library tile) starts with no variant', () => {
  for (const type of Object.keys(KINDS)) assert.equal(S.defaultVariant(type), undefined, type);
});

test('a POLY variant asked for is still given', () => {
  const r = D.applyOp(D.emptyDoc(), { op: 'add', part: { type: 'vcvs', variant: 'poly3', id: 'E2', at: [40, 40] } });
  const p = r.doc.parts.find(q => q.id === 'E2');
  assert.equal(p.variant, 'poly3');
  assert.equal(p.p.poly, '0 1 1 1');
  assert.ok(p.pins.length > 4);
});
