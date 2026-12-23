// File > Export SPICE netlist through the WASM engine: the note that lists the parts left out (symbol only) is one
// comment line, whatever the ids and types of those parts hold. In a SPICE deck every line that does not start with
// `*` is a card, so a line break inside a name must not start one (the Rust exporter's rule, bs_engine::export::comment_text).
// Run: node --test ui/tests/netlist-export-notes.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const bg = path.join(here, '..', 'src', 'engine', 'wasm', 'pkg', 'bs_wasm_bg.wasm');
// the WASM engine's bytes, as the single-file viewer hands them over (src/engine/wasm.ts loadWasmModule)
globalThis.__bsWasm = async () => fs.readFileSync(bg);
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());

test('the note of parts left out of the netlist is one comment line', { skip: !fs.existsSync(bg) && 'no WASM package in ui/src/engine/wasm/pkg' }, async () => {
  const W = await vite.ssrLoadModule('/src/engine/wasm.ts');
  const doc = { bsc: 1, name: 't', wires: [], labels: [], probes: [], parts: [
    { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 1 } },
    { id: 'R1', type: 'res', pins: [[0, 0], [0, 4]], p: { r: 1000 } },
    { id: 'U1\nV9 a 0 2\r\n.op', type: 'no_such_part\nR9 a 0 1', variant: 'x \u0085y', pins: [[0, 0], [0, 4]], p: {} },
    { id: 'G', type: 'gnd', pins: [[0, 4]] }] };
  const { text, left } = await W.exportSpiceNetlist(doc);
  assert.equal(left.length, 1, JSON.stringify(left));
  const lines = text.split('\n');
  const note = lines.filter(l => l.startsWith('* Left out'));
  assert.equal(note.length, 1, text);
  assert.ok(note[0].includes('U1 V9 a 0 2  .op'), note[0]);
  // the cards are the engine's own: the source, the resistor and .end, nothing from the note
  const cards = lines.filter(l => l.trim() && !l.startsWith('*'));
  assert.deepEqual(cards, ['V1 N_0_0 0 DC 1e0', 'R1 N_0_0 0 1e3', '.end'], text);
});
