// Modules kept in their own .bsc files (sheets[].file, desktop app), item 2.8:
// 1. A module file is named relative to the folder of the file that names it (docs/ARCHITECTURE.md, bs-engine hier.rs).
//    The app read and wrote every module file relative to the top circuit's folder, so a module inside a module kept
//    in a subfolder (blocks/amp.bsc naming stage.bsc = blocks/stage.bsc) was not found in the window (left out of the
//    simulation, though bspice ran it), and a Save wrote it beside the top circuit instead of into its own file.
// 2. Save As into another folder writes the module files there, beside the copy. A file of that name already there
//    (another design's module) was written over without a word; it is now left alone and the save says so.
// Run: node --test ui/tests/w3f-module-files.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));

// a stand-in for the desktop side: files in a map, writes recorded
const files = new Map();
const writes = [];
let dialogPath = 'C:/x/top.bsc'; // what the Save dialog answers
globalThis.window = globalThis;
globalThis.__TAURI_INTERNALS__ = {
  transformCallback() { return 1; }, unregisterCallback() {},
  async invoke(cmd, a) {
    if (cmd === 'read_text') { if (!files.has(a.path)) throw new Error('not found: ' + a.path); return files.get(a.path); }
    if (cmd === 'save_file') { const p = a.path ?? dialogPath; files.set(p, a.text); writes.push(p); return p; }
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
const box = (id, file) => ({ id, name: id, file, at: [0, 0], size: [10, 10], pins: [{ name: 'IN', side: 'l', offset: 2 }] });
const amp = () => JSON.stringify({ bsc: 1, name: 'amp', parts: [], wires: [], labels: [], probes: [], ports: [{ name: 'IN', at: [0, 0] }], sheets: [box('S2', 'stage.bsc')] });
const top = file => ({ bsc: 1, name: 'top', parts: [], wires: [], labels: [], probes: [], sheets: [box('S1', file)] });
const r1 = text => JSON.parse(text).parts[0].p.r;

function open(dir, d) {
  C.setSheetReader(f => D.readSheetText(`${dir}/top.bsc`, f));
  assert.equal(C.openDoc(d, `${dir}/top.bsc`), true);
}

test('a module inside a module kept in a subfolder is read from that subfolder, as bspice reads it', async () => {
  files.set('C:/n/blocks/amp.bsc', amp());
  files.set('C:/n/blocks/stage.bsc', stage(2200));
  open('C:/n', top('blocks/amp.bsc'));
  await C.loadSheetFiles();
  const s2 = C.root.peek().sheets[0].doc?.sheets?.[0];
  assert.ok(s2?.doc, 'blocks/stage.bsc is loaded (the window ran the circuit without it)');
  assert.equal(s2.doc.parts[0].p.r, 2200);
});

test('Save writes an edit inside that nested module back to its own file', async () => {
  files.set('C:/m/blocks/amp.bsc', amp());
  files.set('C:/m/blocks/stage.bsc', stage(2200));
  open('C:/m', top('blocks/amp.bsc'));
  await C.loadSheetFiles();
  assert.equal(await C.openSheet('S1'), true);
  assert.equal(await C.openSheet('S2'), true);
  assert.ok(C.applyOps([{ op: 'set', id: 'R1', key: 'r', value: 330 }], 'user'));
  C.gotoSheetLevel(0);
  writes.length = 0;
  assert.equal(await F.saveFile(false), 'C:/m/top.bsc');
  assert.equal(r1(files.get('C:/m/blocks/stage.bsc')), 330, `written: ${writes.join(', ')}`);
  assert.ok(!files.has('C:/m/stage.bsc'), 'nothing is written beside the top circuit');
  assert.equal(C.dirty.peek(), false);
});

test('Save As into another folder leaves another design\'s file of the same name alone', async () => {
  files.set('C:/a/stage.bsc', stage(1000));
  files.set('C:/b/stage.bsc', stage(5)); // a module of another design in the target folder
  open('C:/a', top('stage.bsc'));
  await C.loadSheetFiles();
  dialogPath = 'C:/b/top.bsc';
  writes.length = 0;
  await F.saveFile(true);
  assert.equal(r1(files.get('C:/b/stage.bsc')), 5, 'the other design\'s module file was written over');
  assert.equal(C.filePath.peek(), 'C:/a/top.bsc', 'the copy is not complete: the tab stays on its own file');
  // the agent's save_circuit the same
  files.set('C:/c/stage.bsc', stage(6));
  const { result: r, error } = await B.callAsAgent('save_circuit', { path: 'C:/c/top.bsc' });
  assert.equal(r1(files.get('C:/c/stage.bsc')), 6, 'save_circuit wrote over another design\'s module file');
  assert.ok(error || r?.saved === false, 'save_circuit says the copy is not complete');
});

test('Save As into another folder still writes the module files there, and an identical one is fine', async () => {
  files.set('C:/p/stage.bsc', stage(1000));
  open('C:/p', top('stage.bsc'));
  await C.loadSheetFiles();
  dialogPath = 'C:/r/top.bsc';
  assert.equal(await F.saveFile(true), 'C:/r/top.bsc');
  assert.equal(r1(files.get('C:/r/stage.bsc')), 1000);
  assert.equal(C.dirty.peek(), false);
  files.set('C:/q/stage.bsc', files.get('C:/r/stage.bsc')); // the same module, saved there before
  dialogPath = 'C:/q/top.bsc';
  assert.equal(await F.saveFile(true), 'C:/q/top.bsc');
  assert.equal(C.dirty.peek(), false);
});
