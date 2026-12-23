// BUG-HN3-2: an error that rounds to zero was shown with a minus sign: "-0.00 dB" (attenuator, 0.1 dB pad into 5 kohm) and
// "-0.000 %" (divider, E96 pair). A value that rounds to zero has no sign of its own ("+0.00 dB" as an exact zero already shows).
// Run: node --test ui/tests/calc-signed-zero.test.mjs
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
const num = await vite.ssrLoadModule('/src/calc/lib/num.ts');
const st = (id, v, c, solve) => { const d = types.CALCS.find(x => x.id === id), s = { v: {}, c: {}, solve }; for (const f of d.fields) s.v[f.key] = f.value; for (const ch of d.choices ?? []) s.c[ch.key] = ch.value; Object.assign(s.v, v); Object.assign(s.c, c); return [d, s]; };
test('signedFixed', () => {
  assert.equal(num.signedFixed(-0.0004, 2), '+0.00');
  assert.equal(num.signedFixed(0, 2), '+0.00');
  assert.equal(num.signedFixed(-0.006, 2), '-0.01');
  assert.equal(num.signedFixed(0.37, 1), '+0.4');
});
test('attenuator: the error of a pad that rounds to 0.00 dB has no minus', () => {
  const [d, s] = st('atten', { db: 0.1, z: 5000 }, { e: 'exact' });
  const r = d.solve(s), e = r.outputs.find(o => o.label === 'Error');
  assert.ok(!/^-0\.00/.test(e.text), e.text);
  for (const row of r.visuals?.[1]?.rows ?? d.visuals(s, r)[1].rows) assert.ok(!/^-0\.000 /.test(row[4]), row[4]);
});
test('divider: a pair whose error rounds to 0.000 % has no minus', () => {
  const [d, s] = st('divider', { vs: 10, r1: 47, r2: 9100, vin: 10, vout: 3.3, rtot: 20000, rl: 1e6 }, { mode: 'pick', e: 'E96', load: 'yes' }, 'vo');
  const r = d.solve(s), e = r.outputs.find(o => o.label === 'Error');
  assert.ok(!/^-0\.000/.test(e.text), e.text);
});
