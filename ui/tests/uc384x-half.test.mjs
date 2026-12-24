// The toggle of the 50 % UC384x types (half) in the JS engine, as in crates/bs-engine/tests/it/f13_uc384x_latch.rs.
// Run: node --test ui/tests/uc384x-half.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true, include: [] } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
// ms of real time for one advance: never the limit, or a busy machine would stop the run early
const BUDGET = 1e6;

/** pulses at OUT in 0.4 ms with 10 kohm and 1.5 nF at RTCT, FB low */
function pulses(p) {
  const parts = [['V1', 'vdc', { v: 12 }, ['vcc', '0']], ['U1', 'uc384x', p, ['comp', '0', '0', 'rt', '0', 'out', 'vcc', 'ref']],
    ['RT', 'res', { r: 1e4 }, ['ref', 'rt']], ['CT', 'cap', { c: 1.5e-9 }, ['rt', '0']], ['CR', 'cap', { c: 1e-7 }, ['ref', '0']], ['RG', 'res', { r: 1000 }, ['out', '0']]];
  const P = [], L = [];
  parts.forEach(([id, type, q, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, pins, p: q });
    nets.forEach((n, j) => { if (n === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: n, at: pins[j] }); });
  });
  const e = new JsEngine();
  assert.deepEqual(e.load({ bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [] }).filter(x => x.severity === 'error'), []);
  e.advance(4e-4, BUDGET);
  return e.frame().extra.U1.cycles;
}

test('half leaves out every other pulse', () => {
  const all = pulses({}), half = pulses({ half: 1 });
  assert.ok(all > 30 && Math.abs(half - all / 2) <= 1, `${half} of ${all}`);
});
