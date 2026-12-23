// FR2 review, F1 a late file-change event of another file.
// Run: node --test ui/tests/file-watch-event.test.mjs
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

test('F1: a late change event of the file watched before does not land in the tab switched to', async () => {
  C.openDoc(circuit('circuit A', 1000), A);
  // the window's callback as bridge.ts builds it: the event's path must be the watched file, and the open one
  const watch = p => D.watchFile(p, (text, evPath) => { if (D.eventIsForFile(evPath, p, C.filePath.peek())) C.diskChanged(text, p); });
  let unwatch = await watch(A);
  const inFlight = { path: A, text: JSON.stringify(circuit('circuit A', 2222)) };
  C.openTab(circuit('circuit B', 47), B);
  unwatch(); unwatch = await watch(B);
  assert.equal(tauri.watched, B);
  rustEmit('file://changed', inFlight); // the watcher thread of a.bsc wakes up and emits
  assert.equal(C.filePath.peek(), B);
  assert.equal(C.root.peek().name, 'circuit B', 'tab b.bsc must keep its own circuit');
  assert.equal(C.dirty.peek(), false);
  // an event of the file that is open still reloads it
  rustEmit('file://changed', { path: B.toLowerCase(), text: JSON.stringify(circuit('circuit B', 99)) });
  assert.equal(C.root.peek().parts.find(p => p.id === 'R1').p.r, 99);
  unwatch();
});

test('F1: eventIsForFile ignores case and slash direction, and refuses another file', () => {
  assert.equal(D.eventIsForFile('c:/x/A.bsc', 'C:\\x\\a.bsc', 'C:\\x\\a.bsc'), true);
  assert.equal(D.eventIsForFile(A, B, B), false);
  assert.equal(D.eventIsForFile(B, B, A), false); // the open tab is another file
  assert.equal(D.eventIsForFile(null, B, B), false);
});

