// Reading a choke's datasheet tables (ui/src/editor/cmc.ts): units, headers, delimiters, columns and the refusals.
// Run: node --test ui/tests/cmc-curve.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/editor/cmc.ts');

test('quantities with prefixes and units', () => {
  assert.equal(C.parseQty('100k', 1), 1e5);
  assert.equal(C.parseQty('1MHz', 1, 'Hz'), 1e6);
  assert.equal(C.parseQty('2.2kΩ', 1, 'Ω'), 2200);
  assert.equal(C.parseQty('47 µH', 1, 'H'), 47e-6);
  assert.equal(C.parseQty('1meg', 1), 1e6);
  assert.equal(C.parseQty('5', 1e6), 5e6);            // no prefix: the unit of the column
  assert.equal(C.parseQty('150mΩ', 1, 'Ω'), 0.15);
  assert.ok(Number.isNaN(C.parseQty('abc', 1)));
  assert.equal(C.parseQty('1e-6H', 1, 'H'), 1e-6);
});

test('a pasted table with a header, tabs, commas and mixed units', () => {
  const r = C.parseImpedanceTable('Frequency [MHz]\t|Z| [Ohm]\n0.1\t520\n1\t2100\n10, 2.4k\n100;1.1k\n300  600', 1e6, 1);
  assert.equal(r.error, undefined);
  assert.deepEqual(r.rows, [[1e5, 520], [1e6, 2100], [1e7, 2400], [1e8, 1100], [3e8, 600]]);
  assert.equal(r.columns, 'f, |Z|');
  assert.ok(r.notes.some(n => /header/.test(n)));
});

test('explicit units in the cells win over the column units', () => {
  const r = C.parseImpedanceTable('100kHz 0.52kΩ\n1MHz 2.1kΩ\n10MHz 2400\n', 1, 1);
  assert.deepEqual(r.rows, [[1e5, 520], [1e6, 2100], [1e7, 2400]]);
});

test('R and X columns give |Z|; four columns are kept', () => {
  const r3 = C.parseImpedanceTable('1e6 300 400\n2e6 500 1200', 1, 1);
  assert.deepEqual(r3.rows.map(x => x.map(v => Math.round(v))), [[1e6, 500, 300, 400], [2e6, 1300, 500, 1200]]);
  const r4 = C.parseImpedanceTable('1e6 500 300 400\n2e6 1300 500 1200', 1, 1);
  assert.equal(r4.rows[0].length, 4);
  assert.equal(r4.columns, 'f, |Z|, R, X');
});

test('bad text is refused with the line', () => {
  assert.match(C.parseImpedanceTable('', 1, 1).error, /no numbers/);
  assert.match(C.parseImpedanceTable('1 2\n3', 1, 1).error, /different numbers of columns/);
  assert.match(C.parseImpedanceTable('1 2\nx y', 1, 1).error, /line 2/);
  assert.match(C.parseImpedanceTable('1 2 3 4 5', 1, 1).error, /columns/);
});

test('current and inductance table, and the text a stored table shows', () => {
  const r = C.parsePairTable('I(A) L(uH)\n0 1000\n1 900\n2 500', 1, 1e-6, 'A', 'H');
  assert.deepEqual(r.rows, [[0, 1e-3], [1, 9e-4], [2, 5e-4]]);
  const t = C.tableText([[1e5, 520], [1e6, 2100]]);
  assert.equal(t, '100000\t520\n1000000\t2100'.replace('100000', '1.0000e+5').replace('1000000', '1.0000e+6'));
  assert.deepEqual(C.parseImpedanceTable(t, 1, 1).rows, [[1e5, 520], [1e6, 2100]]);
});
