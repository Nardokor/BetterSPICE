// Where the editor reads and writes a module's own file (sheets[].file): inside the circuit's folder (a subfolder is
// fine). A path with a drive, share or root, or one that climbs out of the folder with .., is never read, opened or
// saved, the same rule as the engine's sheet loader (crates/bs-engine/tests/it/sheet_paths.rs). The desktop side also
// resolves links before it reads or writes (src-tauri read_sheet_text / write_sheet_text).
// Run: node --test ui/tests/sheet-file-paths.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/state/circuit.ts');

const OUTSIDE = ['C:/other/s.bsc', 'C:\\other\\s.bsc', 'C:s.bsc', '/other/s.bsc', '\\other\\s.bsc', '\\\\host\\share\\s.bsc', '//host/share/s.bsc', '\\\\?\\C:\\other\\s.bsc'];
const CLIMBS = ['../s.bsc', '../../s.bsc', '../near/s.bsc', '..\\near\\s.bsc', './../s.bsc', 'blocks/../../s.bsc', '../../../../../../../../s.bsc'];
const INSIDE = ['s.bsc', './s.bsc', 'blocks/s.bsc', 'blocks/../s.bsc', 'blocks\\s.bsc'];
const child = JSON.stringify({ bsc: 1, name: 'child', parts: [], wires: [], labels: [], probes: [] });
const sheet = (id, file) => ({ id, name: id, at: [10, 0], size: [6, 6], pins: [], file });
const withSheets = files => ({ bsc: 1, name: 'top', parts: [], wires: [], labels: [], probes: [], sheets: files.map((f, i) => sheet(`S${i + 1}`, f)) });

test('a module file path stays inside the circuit folder; drive, share, root and .. out of the folder are refused', () => {
  for (const f of INSIDE) assert.equal(C.sheetFilePath('C:/work/top.bsc', f), 'C:/work/' + f, f);
  for (const f of [...OUTSIDE, ...CLIMBS]) assert.equal(C.sheetFilePath('C:/work/top.bsc', f), null, f);
});

test('a module inside a subfolder names its own files from that subfolder, never above the circuit folder', () => {
  assert.equal(C.sheetFileIsRelative('../s.bsc', 'blocks'), true);
  assert.equal(C.sheetFileIsRelative('../../s.bsc', 'blocks'), false);
  assert.equal(C.sheetFileIsRelative('../s.bsc', ''), false);
  assert.equal(C.sheetFileIsRelative('x/../../s.bsc', 'blocks'), true);
  assert.equal(C.sheetFileIsRelative('x/../../../s.bsc', 'blocks'), false);
});

test('opening a circuit reads only module files inside its folder', async () => {
  const asked = new Set();
  C.setSheetReader(async f => { asked.add(f); return child; });
  try {
    C.docDiags.value = [];
    C.openDoc(withSheets([...OUTSIDE, ...CLIMBS, ...INSIDE]), 'C:/work/top.bsc');
    await C.loadSheetFiles();
    assert.deepEqual([...asked].sort(), ['./s.bsc', 'blocks/../s.bsc', 'blocks/s.bsc', 'blocks\\s.bsc', 's.bsc'].sort(), 'the reader was asked for a path outside the circuit folder');
    const left = C.docDiags.peek().filter(d => /drive, share or root|outside the circuit/.test(d.message));
    assert.equal(left.length, OUTSIDE.length + CLIMBS.length, JSON.stringify(C.docDiags.peek().map(d => d.message)));
  } finally { C.setSheetReader(null); }
});

test('opening a module by hand does not read a path outside the circuit folder', async () => {
  for (const f of [...OUTSIDE, ...CLIMBS]) {
    let called = false;
    C.setSheetReader(null);
    C.openDoc(withSheets([f]), 'C:/work/top.bsc');
    const ok = await C.openSheet('S1', async () => { called = true; return child; });
    assert.equal(called, false, f);
    assert.equal(ok, false, f);
  }
});

test('a module with a path outside the circuit folder is never saved to that path', async () => {
  const top = withSheets([...OUTSIDE, ...CLIMBS, 'kept.bsc']);
  const doc = JSON.parse(child);
  top.sheets = top.sheets.map(s => ({ ...s, doc }));
  const files = new Map(top.sheets.map(s => [s.file, doc]));
  const out = C.sheetFilesToSave(top, files).map(s => s.file);
  assert.deepEqual(out, ['kept.bsc']);
  // and the writer itself skips such a path if it is handed one
  const wrote = [];
  await C.writeSheetFiles('C:/work/top.bsc', 'C:/work/top.bsc', [...OUTSIDE, ...CLIMBS, 'kept.bsc'].map(file => ({ file, text: 'x' })), { read: async () => { throw new Error('none'); }, write: async (to) => { wrote.push(to); } });
  assert.deepEqual(wrote, ['C:/work/kept.bsc']);
});
