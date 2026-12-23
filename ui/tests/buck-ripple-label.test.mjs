// ENG-13: the averaged converter block's ripple is a set value, and the Inspector says so.
// Run: node --test ui/tests/buck-ripple-label.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const M = await vite.ssrLoadModule('/src/panels/inspector/devparams.ts');

test('the ripple field of an averaged switching block says it is averaged', () => {
  const all = Object.values(M.DEV_PARAMS).flat();
  const r = all.find(d => d && d.key === 'ripple' && /averaged/i.test(d.label ?? ''));
  assert.ok(r, 'a ripple field labelled averaged');
  assert.match(r.note ?? '', /averaged/i);
});
