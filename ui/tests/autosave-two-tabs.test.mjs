// FR2 review, F5 two browser tabs and the autosave copy.
// Run: node --test ui/tests/autosave-two-tabs.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));

// a stand-in for the Tauri side: one watched file at a time (watcher.rs), events to whoever listens
const tauri = { listeners: new Map(), seq: 0, cbs: new Map(), cbSeq: 0, watched: null };
globalThis.window = globalThis;
globalThis.__TAURI_INTERNALS__ = {
  transformCallback(cb) { const id = ++tauri.cbSeq; tauri.cbs.set(id, cb); return id; },
  unregisterCallback(id) { tauri.cbs.delete(id); },
  async invoke(cmd, args) {
    if (cmd === 'plugin:event|listen') { const id = ++tauri.seq; tauri.listeners.set(id, { event: args.event, handler: args.handler }); return id; }
    if (cmd === 'plugin:event|unlisten') { tauri.listeners.delete(args.eventId); return null; }
    if (cmd === 'watch_file') { tauri.watched = args.path; return null; }
    if (cmd === 'unwatch_file') { const w = tauri.watched; tauri.watched = null; return w; }
    throw new Error('not in this stand-in: ' + cmd);
  },
};
globalThis.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener(_event, id) { tauri.listeners.delete(id); } };
const rustEmit = (event, payload) => { for (const [id, l] of tauri.listeners) if (l.event === event) tauri.cbs.get(l.handler)?.({ event, id, payload }); };

const store = new Map();
globalThis.localStorage = {
  getItem: k => (store.has(k) ? store.get(k) : null), setItem: (k, v) => { store.set(k, String(v)); }, removeItem: k => { store.delete(k); },
  get length() { return store.size; }, key: i => [...store.keys()][i] ?? null,
};

const mk = () => createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
const vite = await mk();
const vite2 = await mk();
after(async () => { await vite.close(); await vite2.close(); });
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const U = await vite.ssrLoadModule('/src/state/ui.ts');
const D = await vite.ssrLoadModule('/src/agent/desktop.ts');

const circuit = (name, r) => ({ bsc: 1, name, parts: [
  { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } },
  { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r } },
  { id: 'G', type: 'gnd', pins: [[0, 4]] }], wires: [[0, 4, 4, 4]], labels: [], probes: [] });
const A = 'C:\\x\\a.bsc', B = 'C:\\x\\b.bsc';

test("F5: a second browser tab leaves the first one's unsaved circuit and crash copy alone", async () => {
  store.clear();
  const C1 = await vite.ssrLoadModule('/src/state/circuit.ts');
  const A1 = await vite.ssrLoadModule('/src/state/autosave.ts');
  const C2 = await vite2.ssrLoadModule('/src/state/circuit.ts');
  const A2 = await vite2.ssrLoadModule('/src/state/autosave.ts');
  const T1 = await vite.ssrLoadModule('/src/state/tabs.ts');
  const T2 = await vite2.ssrLoadModule('/src/state/tabs.ts');
  assert.notEqual(T1.tabId, T2.tabId);
  for (const t of C1.docs.peek().slice(1)) C1.closeTab(t.id);
  C1.openDoc(circuit('my work', 1000), null);
  C1.applyOps([{ op: 'set', id: 'R1', key: 'r', value: 4700 }], 'user');
  assert.equal(A1.autosaveNow(), 1);
  const copy = [...store.keys()].filter(k => k.startsWith(A1.AUTOSAVE_KEY));
  assert.equal(copy.length, 1);
  // browser tab 2 opens the app while tab 1 is open
  assert.equal(T2.otherTabAlive(), true);
  assert.equal(A2.recoverAutosave(), 0, 'tab 2 must not recover the live work of tab 1');
  A2.autosaveNow();
  assert.equal(C1.dirty.peek(), true);
  assert.ok(store.has(copy[0]), 'the crash copy of tab 1 is still there after tab 2 autosaved');
  assert.equal(C2.docs.peek().some(t => t.dirty), false);
});

test('F5: the copy of a tab that stopped is recovered, and a reloaded tab finds its own copy', async () => {
  store.clear();
  const A1 = await vite.ssrLoadModule('/src/state/autosave.ts');
  const C1 = await vite.ssrLoadModule('/src/state/circuit.ts');
  const A2 = await vite2.ssrLoadModule('/src/state/autosave.ts');
  const C2 = await vite2.ssrLoadModule('/src/state/circuit.ts');
  for (const t of C1.docs.peek().slice(1)) C1.closeTab(t.id);
  C1.openDoc(circuit('crash me', 1000), null);
  C1.applyOps([{ op: 'set', id: 'R1', key: 'r', value: 4700 }], 'user');
  A1.autosaveNow();
  // tab 1 dies: its heartbeat goes stale (a closed page also removes it)
  for (const k of [...store.keys()]) if (k.startsWith('bspice.alive.')) store.set(k, `${Date.now() - 10 * 60_000}:v`);
  const before = C2.docs.peek().length;
  assert.equal(A2.recoverAutosave(), 1);
  assert.equal(C2.docs.peek().length, before + 1);
  // the same tab reloaded (same id, no heartbeat of any other tab): finds its own copy
  A1.autosaveNow();
  const T1 = await vite.ssrLoadModule('/src/state/tabs.ts');
  for (const k of [...store.keys()]) if (k.startsWith('bspice.alive.') || (k.startsWith(A1.AUTOSAVE_KEY) && !k.endsWith(T1.tabId))) store.delete(k);
  const n = C1.docs.peek().length;
  assert.equal(A1.recoverAutosave(), 1);
  assert.equal(C1.docs.peek().length, n + 1);
});

