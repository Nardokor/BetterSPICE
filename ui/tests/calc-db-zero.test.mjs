// BUG-HN3-1: the dB calculator showed floating point noise where the exact answer is 0 dB (30 dBm into 50 ohm is 1 W is
// "9.643e-16 dBW", 0 dBu into 600 ohm is "9.643e-16 dBm", 1 W is "9.643e-16 dBW"), in the Simple view, and "−0.00 dBW" in the
// Advanced view. References: 0 dBm = 1 mW, 0 dBW = 1 W (so 30 dBm = 0 dBW), 0 dBu = 0.7746 V = 1 mW into 600 ohm (= 0 dBm).
// Run: node --test ui/tests/calc-db-zero.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const types = await vite.ssrLoadModule('/src/calc/types.ts');
await vite.ssrLoadModule('/src/calc/defs/index.ts');
const adv = await vite.ssrLoadModule('/src/calc/adv/db/model.ts');
const d = types.CALCS.find(c => c.id === 'db');
const solve = (unit, x, z) => { const s = { v: {}, c: { tab: 'level', unit }, solve: undefined }; for (const f of d.fields) s.v[f.key] = f.value; s.v.x = x; s.v.z = z; return d.solve(s); };
const text = (r, label) => r.outputs.find(o => o.label === label).text;
test('the textbook zeros show as 0 in the Simple view', () => {
  assert.equal(text(solve('dBm', 30, 50), 'dBW'), '0 dBW');
  assert.equal(text(solve('dBm', 30, 75), 'dBW'), '0 dBW');
  assert.equal(text(solve('dBW', -30, 600), 'dBm'), '0 dBm');
  assert.equal(text(solve('dBu', 0, 600), 'dBm'), '0 dBm');
  assert.equal(text(solve('W', 1, 50), 'dBW'), '0 dBW');
  assert.equal(text(solve('Vpk', 10, 50), 'dBW'), '0 dBW');
});
test('real small levels are kept', () => {
  assert.equal(text(solve('dBm', 30.001, 50), 'dBW'), '0.001 dBW');
  assert.equal(text(solve('dBm', -30, 50), 'dBW'), '-60 dBW');
});
test('no minus sign on a zero in the Advanced view', () => {
  assert.equal(adv.fdb(-4.8e-16, 'dBW', 2), '0.00 dBW');
  assert.equal(adv.fdb(-0.004, 'dB', 2), '0.00 dB');
  assert.equal(adv.fdb(-0.006, 'dB', 2), '−0.01 dB');
  assert.equal(adv.fdb(1.5, 'dB', 1), '1.5 dB');
});
