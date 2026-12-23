// A module kept in its own .bsc file (sheets[].file, desktop app) is written back to that file by every Save: the agent's
// save_circuit wrote only the top circuit and marked the tab saved, so edits made inside the module were lost when the
// window closed (no unsaved prompt). File > Save already wrote them (9ff6e5c51). The sheet files are the ones of the tab
// being saved, taken before the dialog or the write: a tab switch meanwhile saved the other tab's list.
// Run: node --test ui/tests/save-sheet-files-agent.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));

// a stand-in for the desktop side: files in a map, saves and writes recorded
const files = new Map();
const writes = [];
let hold = null; // a save that waits (the Save dialog is open) until released
let dialogPath = 'C:/x/top.bsc'; // what the Save dialog answers
globalThis.window = globalThis;
globalThis.__TAURI_INTERNALS__ = {
  transformCallback() { return 1; }, unregisterCallback() {},
  async invoke(cmd, a) {
    if (cmd === 'read_text') { if (!files.has(a.path)) throw new Error('not found: ' + a.path); return files.get(a.path); }
    if (cmd === 'save_file') { if (hold) await hold; const p = a.path ?? dialogPath; files.set(p, a.text); writes.push(p); return p; }
    if (cmd === 'read_sheet_text') { const p = a.circuit.replace(/[\/][^\/]*$/, '') + '/' + a.file; if (!files.has(p)) throw new Error('not found: ' + p); return files.get(p); }
    if (cmd === 'write_sheet_text') { const p = a.circuit.replace(/[\/][^\/]*$/, '') + '/' + a.file; files.set(p, a.text); writes.push(p); return null; }
    if (cmd === 'write_text') { files.set(a.path, a.text); writes.push(a.path); return null; }
    return null;
  },
};
globalThis.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
const store = new Map();
globalThis.localStorage = { getItem: k => (store.has(k) ? store.get(k) : null), setItem: (k, v) => { store.set(k, String(v)); }, removeItem: k => { store.delete(k); }, get length() { return store.size; }, key: i => [...store.keys()][i] ?? null };

const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); });
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const F = await vite.ssrLoadModule('/src/editor/file.ts');
const B = await vite.ssrLoadModule('/src/agent/bridge.ts');
const D = await vite.ssrLoadModule('/src/agent/desktop.ts');

const stage = r => JSON.stringify({ bsc: 1, name: 'stage', parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r } }], wires: [], labels: [], probes: [], ports: [{ name: 'IN', at: [0, 0] }] });
const top = () => ({ bsc: 1, name: 'top', parts: [], wires: [], labels: [], probes: [],
  sheets: [{ id: 'S1', name: 'Stage', file: 'stage.bsc', at: [0, 0], size: [10, 10], pins: [{ name: 'IN', side: 'l', offset: 2 }] }] });
const sheetR = p => JSON.parse(files.get(p)).parts[0].p.r;

/** Open top.bsc with its module file read, then edit R1 inside the module (as the user or an agent does). */
async function openAndEditInside(dir) {
  files.set(`${dir}/stage.bsc`, stage(1000));
  C.setSheetReader(f => D.readSheetText(`${dir}/top.bsc`, f));
  assert.equal(C.openDoc(top(), `${dir}/top.bsc`), true);
  await C.loadSheetFiles();
  assert.equal(await C.openSheet('S1'), true);
  assert.ok(C.applyOps([{ op: 'set', id: 'R1', key: 'r', value: 777 }], 'user'));
  C.gotoSheetLevel(0);
  assert.equal(C.dirty.peek(), true);
}

test('the agent\'s save_circuit writes the module file with the edit made inside it', async () => {
  await openAndEditInside('C:/x');
  writes.length = 0;
  const { result: r, error } = await B.callAsAgent('save_circuit', {});
  assert.equal(error, undefined);
  assert.equal(r.saved, true);
  assert.ok(writes.includes('C:/x/stage.bsc'), `the module file is written: ${writes.join(', ')}`);
  assert.equal(sheetR('C:/x/stage.bsc'), 777);
  assert.equal(C.dirty.peek(), false);
});

test('the agent\'s save_circuit to a new path writes the module file beside it', async () => {
  await openAndEditInside('C:/y');
  writes.length = 0;
  const { result: r, error } = await B.callAsAgent('save_circuit', { path: 'C:/z/copy.bsc' });
  assert.equal(error, undefined);
  assert.equal(r.saved, true);
  assert.equal(sheetR('C:/z/stage.bsc'), 777);
  assert.equal(sheetR('C:/y/stage.bsc'), 1000, 'the old module file is left as it was');
});

test('File > Save writes the module files of the tab it saves, even when another tab is shown when the dialog returns', async () => {
  await openAndEditInside('C:/w');
  const mine = C.activeDoc.peek();
  // Save as: the dialog is open while the user (or an agent) switches to another tab
  let release; hold = new Promise(res => { release = res; });
  dialogPath = 'C:/v/top.bsc';
  writes.length = 0;
  const saving = F.saveFile(true);
  await new Promise(res => setTimeout(res, 10));
  C.openTab({ bsc: 1, name: 'other', parts: [], wires: [], labels: [], probes: [] }, null);
  assert.notEqual(C.activeDoc.peek(), mine);
  hold = null; release();
  assert.equal(await saving, 'C:/v/top.bsc');
  const at = writes.find(p => /stage\.bsc$/.test(p));
  assert.equal(at, 'C:/v/stage.bsc', `the module file is written: ${writes.join(', ')}`);
  assert.equal(sheetR(at), 777);
});
