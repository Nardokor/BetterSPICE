// A crash copy that does not reopen is kept under bspice.autosave.failed and the toast says so (2132ac24e). Every
// writer of that key replaced what it held: a second copy that failed (the next start, or the session's tabs and the
// autosave copies of one start) deleted the first one, whose toast had said it was kept.
// Run: node --test ui/tests/autosave-failed-kept.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
globalThis.window = globalThis;
const store = new Map();
globalThis.localStorage = {
  getItem: k => (store.has(k) ? store.get(k) : null), setItem: (k, v) => { store.set(k, String(v)); }, removeItem: k => { store.delete(k); },
  get length() { return store.size; }, key: i => [...store.keys()][i] ?? null,
};
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); });
const A = await vite.ssrLoadModule('/src/state/autosave.ts');

// a copy that cannot reopen: a format version this app does not read
const bad = name => ({ title: `${name}.bsc`, path: null, text: JSON.stringify({ bsc: 7, name, parts: [] }) });
const leave = (...docs) => store.set(A.AUTOSAVE_KEY, JSON.stringify({ time: Date.now(), docs }));
const kept = () => JSON.parse(store.get(A.AUTOSAVE_FAILED_KEY) ?? '{"docs":[]}').docs.map(d => d.title);

test('a copy that does not reopen stays kept when a later one fails too', () => {
  leave(bad('first'));
  assert.equal(A.recoverAutosave(), 0);
  assert.deepEqual(kept(), ['first.bsc']);
  // the next start: another copy fails to reopen
  leave(bad('second'));
  assert.equal(A.recoverAutosave(), 0);
  assert.deepEqual(kept().sort(), ['first.bsc', 'second.bsc'], 'the first kept copy is still there');
  // the same copy failing again is kept once
  leave(bad('second'));
  A.recoverAutosave();
  assert.deepEqual(kept().sort(), ['first.bsc', 'second.bsc']);
});
