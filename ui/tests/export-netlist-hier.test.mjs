// P17: File > Export SPICE netlist with sheets as subcircuits. The ROOT document goes to exportSpice(json, true) through
// exportSpiceNetlist(doc, true); the flat call is unchanged (sheets flattened, no .subckt). A sheet whose file is not loaded is refused.
// Run: node --test ui/tests/export-netlist-hier.test.mjs   (needs ui/src/engine/wasm/pkg with the hier argument: scripts/ensure-wasm.mjs)
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const pkg = path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
globalThis.__bsWasm = async () => fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm'));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const W = await vite.ssrLoadModule('/src/engine/wasm.ts');
const F = await vite.ssrLoadModule('/src/editor/flatten.ts');
const dir = path.join(here, '..', '..', 'crates', 'bs-engine', 'tests', 'circuits', 'p17');
const rd = f => JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'));
/** the circuit as the app holds it: each sheet file loaded into its `doc` */
const loaded = () => { const d = rd('sheet-twice.bsc'); for (const s of d.sheets) { s.doc = rd(s.file); } return d; };

test('hier: one .subckt, an X line per placed sheet, the root document with its sheets', async () => {
  const { text } = await W.exportSpiceNetlist(loaded(), true);
  assert.equal((text.match(/^\.subckt /gm) || []).length, 1, text);
  assert.equal(text.split('\n').filter(l => /^X/i.test(l)).length, 2, text);
  assert.match(text, /\.end\s*$/);
});

test('flat: the same circuit flattened gives no .subckt and no X lines (unchanged path)', async () => {
  const fl = F.flatten(loaded());
  const { text } = await W.exportSpiceNetlist(fl.doc);
  assert.ok(!/\.subckt/i.test(text) && !text.split('\n').some(l => /^X/i.test(l)), text);
  assert.match(text, /\.end\s*$/);
});

test('hier: a sheet whose file is not loaded is refused with a diagnostic, not left out silently', async () => {
  const d = rd('sheet-twice.bsc'); // sheets carry only `file`, which the browser cannot read
  await assert.rejects(() => W.exportSpiceNetlist(d, true), e => Array.isArray(e.diags) && /not loaded|amp\.bsc/.test(e.message));
});

test('hier: a vendor part inside a sheet is refused with the engine message', async () => {
  const d = rd('vendor-in-sheet.bsc');
  for (const s of d.sheets || []) if (s.file && !s.doc) s.doc = rd(s.file);
  await assert.rejects(() => W.exportSpiceNetlist(d, true), e => /vendor/i.test(e.message));
});
