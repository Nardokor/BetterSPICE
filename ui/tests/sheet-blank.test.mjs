// The canvas shows its "Empty sheet" hint only while nothing is drawn (shell/sheetBlank.ts): a sheet holding only power
// flags showed the hint over the flags.
// Run: node --test ui/tests/sheet-blank.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { sheetIsBlank } = await vite.ssrLoadModule('/src/shell/sheetBlank.ts');

const blank = () => ({ bsc: 1, name: 'x', sim: {}, parts: [], wires: [], labels: [], probes: [] });

test('a new sheet is blank', () => {
  assert.equal(sheetIsBlank(blank()), true);
  assert.equal(sheetIsBlank({ ...blank(), power: [], globals: [], graphics: [] }), true);
});

test('a sheet holding only power flags is not blank (plain flag and a flag with a voltage)', () => {
  assert.equal(sheetIsBlank({ ...blank(), power: [{ net: 'VCC', at: [0, 0], style: 'bar' }] }), false);
  assert.equal(sheetIsBlank({ ...blank(), power: [{ net: '+5V', at: [4, 0], style: 'bar', v: 5 }] }), false);
});

test('parts, wires, labels and graphics each make the sheet not blank', () => {
  assert.equal(sheetIsBlank({ ...blank(), parts: [{ type: 'res', id: 'R1', pins: [[0, 0], [0, 4]], p: {} }] }), false);
  assert.equal(sheetIsBlank({ ...blank(), wires: [[0, 0, 4, 0]] }), false);
  assert.equal(sheetIsBlank({ ...blank(), labels: [{ name: 'A', at: [0, 0] }] }), false);
  assert.equal(sheetIsBlank({ ...blank(), graphics: [{ kind: 'text', at: [0, 0], text: 'note' }] }), false);
});

test('a sheet holding only a bus entry is not blank (HA: the hint was drawn over it)', () => {
  assert.equal(sheetIsBlank({ ...blank(), busEntries: [{ at: [2, 2], to: [3, 1] }] }), false);
  assert.equal(sheetIsBlank({ ...blank(), busEntries: [] }), true);
});
