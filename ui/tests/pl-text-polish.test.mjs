// 0.7.0 text polish (PL): a POLY controlled source shows POLY under its symbol (its plain gain is not used), the
// tours write keys through {key:command} so a rebound key shows as the user has it, and the tour prose has no semicolons.
// Run: node --test ui/tests/pl-text-polish.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const G = await vite.ssrLoadModule('/src/editor/geometry.ts');

test('a POLY source shows POLY, not its unused plain gain', () => {
  const src = (type, variant, p) => ({ id: 'E1', type, variant, pins: [[0, 0], [0, 4], [-4, 0], [-4, 4]], p });
  assert.equal(G.valueText(src('vcvs', undefined, { gain: 10 })), '×10', 'a plain source keeps its gain');
  assert.equal(G.valueText(src('vcvs', undefined, { gain: 10, poly: '0 2 0.5' })), 'POLY');
  assert.equal(G.valueText(src('vccs', 'poly2', { gm: 1e-3, poly: '0 1 1' })), 'POLY(2)');
  assert.equal(G.valueText(src('cccs', undefined, { gain: 3, poly: '  ' })), '×3', 'empty coefficients: the plain gain runs');
});

const tours = ['steps-full.ts', 'steps-quick.ts'].map(f => fs.readFileSync(path.join(here, '..', 'src', 'tutorial', f), 'utf8'));
test('the tours name command keys through {key:...}, never as typed F-keys or shortcuts of registered commands', () => {
  for (const t of tours) {
    // F-keys and Ctrl / Alt shortcuts all belong to commands the user can rebind
    assert.deepEqual(t.match(/<kbd>F\d+<\/kbd>|<kbd>(Ctrl|Alt)<\/kbd>/g) ?? [], []);
  }
});
test('the tour prose has no semicolons', () => {
  const bad = [];
  for (const t of tours) for (const m of t.matchAll(/'((?:[^'\\]|\\.)*)'/g)) {
    const s = m[1];
    if (/[A-Za-z>)\]}]\s*;\s/.test(s) && (s.match(/[A-Za-z]{3,}/g) ?? []).length > 4 && !/\b(const|let|return|if)\b|\.value|=>|\.peek\(/.test(s)) bad.push(s.slice(0, 80));
  }
  assert.deepEqual(bad, []);
});
