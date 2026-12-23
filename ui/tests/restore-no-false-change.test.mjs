// FR2 review, F6 no false "changed on disk" after a restore.
// Run: node --test ui/tests/restore-no-false-change.test.mjs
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

// what the autosave keeps for an unsaved file tab, and what a restart does with it
const restoreFrom = (entry, p) => {
  const id = C.openTab(entry.text, p);
  C.markUnsaved();
  C.setRestoredBase(entry.base, id);
  return id;
};
const keptCopy = (onDisk, p) => {
  const first = C.openTab(onDisk, p);
  C.applyOps([{ op: 'set', id: 'R1', key: 'r', value: 777 }], 'user');
  const e = C.dirtyDocs().find(d => d.path === p);
  C.closeTab(first);
  return e;
};

test('F6: the file is as it was when the edits began: a restored tab gets no notice', () => {
  const p = 'C:/x/t.bsc';
  const onDisk = C.serialize(circuit('t', 1000));
  const e = keptCopy(onDisk, p);
  assert.ok(e.base, 'the kept copy carries the disk baseline');
  const id = restoreFrom(e, p);
  const before = U.toasts.peek().length;
  assert.equal(C.diskLookedAt(onDisk, p), 'same');
  assert.equal(U.toasts.peek().length, before, 'no notice');
  // the restored tab, autosaved again before any Save, keeps the baseline
  assert.equal(C.dirtyDocs().find(d => d.path === p).base, e.base);
  C.closeTab(id);
});

test('F6: the file changed between the sessions: a restored tab gets the notice', () => {
  const p = 'C:/x/v.bsc';
  const e = keptCopy(C.serialize(circuit('v', 1000)), p);
  const id = restoreFrom(e, p);
  const before = U.toasts.peek().length;
  assert.equal(C.diskLookedAt(C.serialize(circuit('v', 4242)), p), 'conflict');
  assert.ok(U.toasts.peek().length > before);
  assert.match(U.toasts.peek().at(-1).text, /changed on disk/);
  C.closeTab(id);
});

test('F6: an older copy without a baseline says plainly that the file cannot be compared', () => {
  const p = 'C:/x/w.bsc';
  const id = C.openTab(circuit('w', 777), p);
  C.markUnsaved();
  C.setRestoredBase(undefined, id);
  const before = U.toasts.peek().length;
  assert.equal(C.diskLookedAt(C.serialize(circuit('w', 1000)), p), 'unknown');
  assert.match(U.toasts.peek().at(-1).text, /cannot tell whether the file changed/);
  assert.doesNotMatch(U.toasts.peek().at(-1).text, /was changed on disk/);
  assert.equal(U.toasts.peek().length, before + 1);
  C.diskLookedAt(C.serialize(circuit('w', 1000)), p); // said once
  assert.equal(U.toasts.peek().length, before + 1);
  // a write that arrives later is a real event
  assert.equal(C.diskChanged(C.serialize(circuit('w', 1000)), p), 'conflict');
  C.closeTab(id);
});

test('F6: a tab with a saved baseline still gets the real notice at the first look', () => {
  const saved = C.serialize(circuit('u', 1000));
  const id = C.openTab(circuit('u', 1000), 'C:\\x\\u.bsc');
  C.applyOps([{ op: 'set', id: 'R1', key: 'r', value: 5 }], 'user');
  assert.equal(C.diskLookedAt(C.serialize(circuit('u', 4242)), 'C:\\x\\u.bsc'), 'conflict');
  assert.ok(saved);
  C.closeTab(id);
});

