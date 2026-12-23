// The guide's text handling (ui/src/guide/data.ts): section ids from "chapter#title" names, the search over the manual's
// sections, entities in plain text. Run: node --test ui/tests/guide-data.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/guide/data.ts');
const raw = JSON.parse(readFileSync(path.join(here, '../public/guide/guide.json'), 'utf8'));
// the library the way loadGuide builds it
const byKey = new Map(raw.units.map(u => [u.key, u]));
const unitOfId = new Map();
for (const u of raw.units) { unitOfId.set(u.key, u); for (const m of u.html.matchAll(/\sid="([^"]+)"/g)) if (!unitOfId.has(m[1])) unitOfId.set(m[1], u); }
const lib = { ...raw, byKey, unitOfId };

test('"chapter#title" names resolve to the section, case does not matter, an unknown title falls back to the chapter', () => {
  const id = D.resolveId(lib, 'dev-passive#Resistor');
  assert.match(id, /^s\d+-\d+$/);
  assert.equal(unitOfId.get(id).key, 'dev-passive');
  assert.equal(D.resolveId(lib, 'DEV-PASSIVE#resistor'), id);
  assert.equal(D.resolveId(lib, 'dev-passive#No such section'), 'dev-passive');
  assert.equal(D.resolveId(lib, 's18-2'), 's18-2');
});

test('a diagnostic code row resolves, and a code the manual does not list opens the table of codes', () => {
  assert.equal(D.resolveId(lib, 'code-E_NO_GROUND'), 'code-E_NO_GROUND');
  const t = D.resolveId(lib, 'code-E_NOT_A_CODE');
  assert.equal(unitOfId.get(t).key, 'diagnostics');
});

test('search: all words must appear, titles rank first, the codes are found', () => {
  const top = (q, n = 3) => D.search(lib, q).slice(0, n).map(h => `${h.s.unit.key}: ${h.s.title}`);
  assert.ok(top('resistor').some(t => t.startsWith('dev-passive: Resistor')), top('resistor').join(' | '));
  assert.ok(top('phase margin bode', 5).some(t => /phase margin/i.test(t)), top('phase margin bode', 5).join(' | '));
  assert.ok(top('E_NO_GROUND', 5).some(t => t.startsWith('diagnostics')), top('E_NO_GROUND', 5).join(' | '));
  assert.deepEqual(D.search(lib, 'zzzzqqqq'), []);
  assert.deepEqual(D.search(lib, '   '), []);
  const hit = D.search(lib, 'timebase')[0];
  assert.ok(hit.snippet.toLowerCase().includes('timebase'));
});

test('plain text drops tags and decodes entities', () => {
  assert.equal(D.plain('<b>A &amp; B</b> &lt;x&gt; &#181;s&nbsp;ok'), 'A & B <x> µs ok');
});
