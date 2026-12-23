// Hunt HA: the symbol editor's IC-box generator on random pin lists (every side mix, long and empty names, many pins, no-connect
// pins) gives a symbol the audit accepts with no errors and no two pins on one point; parsePinList reads the documented forms.
// Run: node --test ui/tests/ha-symbol-ic.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const M = await vite.ssrLoadModule('/src/symbol-editor/model.ts');
const U = await vite.ssrLoadModule('/src/editor/symbols/usersym.ts');

let seed = 42; const rnd = n => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return (seed >> 8) % n; };
const names = ['VIN', 'VOUT', 'GND', 'EN', 'SW', 'FB', 'COMP', 'BOOT', 'NC', 'PGOOD', 'A', 'B', 'IN+', 'IN-', 'OUT', 'CLK', 'D0', 'D1', 'SDA', 'SCL', 'A_VERY_LONG_PIN_NAME_FOR_TESTING_12345', '', 'Q\u0305', 'VCC', 'VSS', 'EP'];

test('icBox on random pin lists passes the audit', () => {
  const bad = [];
  for (let k = 0; k < 400; k++) {
    const n = 1 + rnd(40);
    const specs = Array.from({ length: n }, (_, i) => ({ number: String(i + 1), name: names[rnd(names.length)], ...(rnd(3) === 0 ? { side: 'lrtb'[rnd(4)] } : {}) }));
    const title = ['', 'U1', 'LM5116', 'A long title for a generated IC symbol'][rnd(4)];
    const keep = rnd(2) === 0;
    const box = M.icBox(specs, title, keep);
    const sym = { bssym: 1, id: 'test', ...box, graphics: [] };
    const a = U.auditSymbol(sym);
    if (a.errors.length) bad.push(`${k} n=${n}: ${a.errors.slice(0, 2).join(' | ')}`);
    if (new Set(box.pins.map(p => p.at.join())).size !== box.pins.length) bad.push(`${k}: two pins on one point`);
    if (box.pins.length !== n) bad.push(`${k}: ${box.pins.length} pins for ${n}`);
  }
  assert.deepEqual(bad.slice(0, 10), []);
});

test('parsePinList: the documented forms', () => {
  assert.deepEqual(M.parsePinList('1 VIN in\n2 GND').map(p => [p.number, p.name, p.function]), [['1', 'VIN', 'in'], ['2', 'GND', undefined]]);
  assert.deepEqual(M.parsePinList('1, VIN').map(p => [p.number, p.name]), [['1', 'VIN']]);
  assert.deepEqual(M.parsePinList('VIN:l\nOUT:r').map(p => [p.number, p.name, p.side]), [['1', 'VIN', 'l'], ['2', 'OUT', 'r']]);
  assert.deepEqual(M.parsePinList('# comment\n\nA\n').map(p => p.name), ['A']);
  assert.deepEqual(M.parsePinList('3 - passive').map(p => [p.number, p.name]), [['3', '']]);
});
