// Share > Save .bsc writes a copy of the circuit for the viewer. It marked the open circuit saved before the Save dialog
// even opened (cancelled or not) and set its file to the bare circuit name, so the unsaved edits left no prompt on close
// and were lost, and Ctrl+S no longer went to the file. It also left modules kept in their own files out of the copy.
// Run: node --test ui/tests/share-save-copy.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
globalThis.window = globalThis;
globalThis.location = { href: 'http://localhost/', search: '', hash: '', origin: 'http://localhost', pathname: '/' };
const store = new Map();
globalThis.localStorage = { getItem: k => (store.has(k) ? store.get(k) : null), setItem: (k, v) => { store.set(k, String(v)); }, removeItem: k => { store.delete(k); }, get length() { return store.size; }, key: i => [...store.keys()][i] ?? null };
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); });
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const A = await vite.ssrLoadModule('/src/shell/adapters.ts');

const stage = { bsc: 1, name: 'stage', parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } }], wires: [], labels: [], probes: [] };
const top = () => ({ bsc: 1, name: 'top', parts: [{ id: 'R9', type: 'res', pins: [[20, 0], [24, 0]], p: { r: 1 } }], wires: [], labels: [], probes: [],
  sheets: [{ id: 'S1', name: 'Stage', file: 'stage.bsc', at: [0, 0], size: [10, 10], pins: [] }] });

test('the share copy leaves the open circuit unsaved and on its own file', async () => {
  C.setSheetReader(async () => JSON.stringify(stage));
  assert.equal(C.openDoc(top(), 'C:/x/top.bsc'), true);
  await C.loadSheetFiles();
  C.applyOps([{ op: 'set', id: 'R9', key: 'r', value: 777 }], 'user');
  assert.equal(C.dirty.peek(), true);
  const text = A.saveDocJson();
  assert.equal(C.dirty.peek(), true, 'still unsaved: the copy is not the circuit\'s file');
  assert.equal(C.filePath.peek(), 'C:/x/top.bsc');
  const d = JSON.parse(text);
  assert.equal(d.parts[0].p.r, 777);
  assert.equal(d.sheets[0].doc?.parts?.[0]?.p?.r, 1000, 'the module kept in its own file is inside the copy');
});

// shell/adapters.ts starts the live view's timers, which would keep node running after the tests
after(() => { setTimeout(() => process.exit(process.exitCode ?? 0), 300); });
