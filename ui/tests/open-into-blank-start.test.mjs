// HX4-7: the start-up leaves one blank "untitled" sheet (state/session.ts closes the untouched example, which logs
// "Opened untitled"). File > Open (and a file handed over from Explorer) then opened the circuit in a new tab and left the
// empty untitled tab beside it: the "fresh start" test required an empty activity log. Now an empty never-saved sheet
// counts as the start document too; a sheet with something on it, or edited, still keeps its tab.
// Run: node --test ui/tests/open-into-blank-start.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
let next = null;
globalThis.window = globalThis;
const store = new Map();
globalThis.localStorage = { getItem: k => (store.has(k) ? store.get(k) : null), setItem: (k, v) => { store.set(k, String(v)); }, removeItem: k => { store.delete(k); }, get length() { return store.size; }, key: i => [...store.keys()][i] ?? null };
globalThis.__TAURI_INTERNALS__ = { transformCallback() { return 1; }, unregisterCallback() {}, async invoke(cmd) { return cmd === 'open_file' ? next : null; } };
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); });
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const F = await vite.ssrLoadModule('/src/editor/file.ts');
const doc = n => JSON.stringify({ bsc: 1, name: n, parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } }], wires: [], labels: [], probes: [] });

test('HX4-7: File > Open replaces the blank sheet the start-up leaves', async () => {
  // the start-up: the untouched example tab is closed, the last tab becomes a blank untitled sheet
  C.closeTab(C.activeDoc.peek());
  assert.equal(C.docs.peek().length, 1);
  assert.ok(C.activity.peek().length > 0, 'the blank sheet logged its opening');
  assert.equal(C.isFreshStart(), true);
  next = { path: 'C:/x/mine.bsc', text: doc('mine') };
  assert.equal(await F.openFile(), true);
  assert.deepEqual(C.docs.peek().map(t => t.title), ['mine.bsc'], 'no stray untitled tab');
});

test('HX4-7: a sheet with something on it, or a saved file, keeps its tab', async () => {
  assert.equal(C.isFreshStart(), false, 'a file is open');
  C.closeTab(C.activeDoc.peek());
  C.applyOps([{ op: 'add', part: { id: 'R9', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1 } } }], 'user');
  assert.equal(C.isFreshStart(), false, 'a part was drawn');
  next = { path: 'C:/x/other.bsc', text: doc('other') };
  assert.equal(await F.openFile(), true);
  assert.equal(C.docs.peek().length, 2);
});

// HX4-18: the same for a dropped file, an import and a share link (shell/adapters.ts openDoc with newTab)
test('HX4-18: a circuit opened "in a new tab" over the blank start sheet replaces it', async () => {
  const A = await vite.ssrLoadModule('/src/shell/adapters.ts');
  while (C.docs.peek().length > 1) C.closeTab(C.docs.peek()[C.docs.peek().length - 1].id);
  C.closeTab(C.activeDoc.peek()); // the blank sheet the start-up leaves
  assert.equal(C.isFreshStart(), true);
  assert.equal(A.openDoc(JSON.parse(doc('dropped')), 'dropped.bsc', { newTab: true }), true);
  assert.deepEqual(C.docs.peek().map(t => t.title), ['dropped.bsc']);
  // a second one goes beside it
  assert.equal(A.openDoc(JSON.parse(doc('second')), 'second.bsc', { newTab: true }), true);
  assert.equal(C.docs.peek().length, 2);
});

// shell/adapters.ts starts the live view's timers, which would keep node running after the tests
after(() => { setTimeout(() => process.exit(process.exitCode ?? 0), 300); });
