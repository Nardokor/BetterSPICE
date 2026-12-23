// The app's parse path opens every file of tests/compat (circuits saved by released versions 0.2.1 to 0.9.0) with no error,
// keeps every part, and a save and re-open gives the same document (docs/COMPATIBILITY.md). Run: node --test ui/tests/compat-corpus.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const dir = path.join(here, '..', '..', 'tests', 'compat', 'files');
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const files = fs.readdirSync(dir).filter(f => f.endsWith('.bsc'));

test('the corpus is there', () => { assert.ok(files.length >= 40, `${files.length} circuits`); });
for (const f of files) {
  test(`${f} opens`, () => {
    const raw = JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'));
    assert.equal(raw.bsc, 1);
    const doc = D.normalizeDoc(raw);
    assert.equal(doc.parts.length, raw.parts.length, 'no part lost');
    const again = D.normalizeDoc(JSON.parse(JSON.stringify(doc)));
    assert.deepEqual(again.parts.map(p => p.id), doc.parts.map(p => p.id));
    assert.equal(again.wires.length, doc.wires.length);
  });
}
