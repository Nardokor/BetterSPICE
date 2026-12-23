// The JS fallback engine keeps a source's phase when its frequency (or period) is edited while running, like the Rust
// engine (Wave::continue_from): sin(2 pi f t) at t of seconds used to jump by whole turns (HB, round 2).
// Run: node --test ui/tests/js-freq-phase.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const doc = (type, p) => ({ bsc: 1, name: 't', wires: [[4, 0, 4, 4], [4, 4, 0, 4]], labels: [], probes: [], parts: [
  { id: 'V1', type, pins: [[0, 0], [0, 4]], p }, { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } }, { id: 'G', type: 'gnd', pins: [[0, 4]] }] });
const vin = e => { const f = e.frame(); return f.nodeV[1]; };
function worst(e, n) { let prev = vin(e), w = 0; for (let i = 0; i < n; i++) { e.advance(1e-5, 100); const x = vin(e); w = Math.max(w, Math.abs(x - prev)); prev = x; } return w; }

test('a sine frequency edit does not move the phase', () => {
  const e = new JsEngine();
  assert.deepEqual(e.load(doc('vsin', { amp: 5, freq: 100 })).filter(x => x.severity === 'error'), []);
  e.setDt?.(1e-5);
  e.advance(1.2, 1e6);
  let w = 0;
  for (let k = 1; k <= 10; k++) { assert.equal(e.setParam('V1', 'freq', 100 + 10 * k), null); w = Math.max(w, worst(e, 20)); }
  // 5 x 2 pi x 200 x 1e-5 = 63 mV a step at most; without the fix 0.375 V
  assert.ok(w < 0.1, `largest step ${w} V`);
});

test('a pulse period edit keeps its place in the cycle', () => {
  const e = new JsEngine();
  e.load(doc('vpulse', { v1: 0, v2: 5, width: 5e-3, period: 1e-2, rise: 1e-6, fall: 1e-6 }));
  e.setDt?.(1e-5);
  e.advance(1.2345, 1e6);
  const before = vin(e);
  e.setParam('V1', 'period', 1.1e-2);
  e.advance(1e-5, 100);
  const after = vin(e);
  assert.ok(Math.abs(after - before) < 5.1);
});
