// FR2 review, F7 Save keeps the text typed inside strings.
// Run: node --test ui/tests/save-keeps-strings.test.mjs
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

test('F7: Save keeps the text typed inside strings, and still puts number pairs on one line', () => {
  const note = 'gain table:  [   1,     10 ]   limits [ -5, 5, 0, 1 ]';
  const code = 'let lut = [ 0.5,   1e3 ];';
  const doc = { bsc: 1, name: 'n', parts: [{ id: 'U1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000, note: code } }], wires: [[0, 4, 4, 4]], labels: [], probes: [],
    graphics: [{ kind: 'text', at: [0, 8], text: note }] };
  assert.equal(C.openDoc(doc, 'C:/x/n.bsc'), true);
  const text = C.serialize();
  const back = JSON.parse(text);
  assert.equal(back.graphics[0].text, note);
  assert.equal(back.parts[0].p.note, code);
  assert.match(text, /\[0, 0\],\n\s+\[4, 0\]/);
  assert.match(text, /\[0, 4, 4, 4\]/);
});
