// HX4-16: the live readings (Measurements, Inspector) searched the part list once per part, so a refresh was quadratic in
// the number of parts: 2.2 s per readout at 30,000 parts, and opening a 60,000-part circuit froze the page for 14 s. Each
// part's reading is now taken at its own index.
// Run: node --test ui/tests/readings-linear.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
globalThis.window = globalThis;
globalThis.location ??= { search: '', hash: '', hostname: 'localhost', href: 'http://localhost/', pathname: '/' };
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); });
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const S = await vite.ssrLoadModule('/src/state/sim.ts');

function bigDoc(n) {
  const parts = [{ id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } }, { id: 'G', type: 'gnd', pins: [[0, 4]] }];
  for (let i = 0; i < n; i++) { const x = (i % 200) * 4, y = Math.floor(i / 200) * 8 + 10; parts.push({ id: 'R' + (i + 1), type: 'res', pins: [[x, y], [x + 4, y]], p: { r: 1000 } }); }
  return { bsc: 1, name: 'big', parts, wires: [], labels: [], probes: [] };
}
function frameFor(d) {
  const netOfPoint = new Map(); let n = 0;
  for (const p of d.parts) for (const q of p.pins) { const k = q[0] + ',' + q[1]; if (!netOfPoint.has(k)) netOfPoint.set(k, n++); }
  return { t: 0, nodeV: Float64Array.from({ length: n }, (_, i) => i % 7), pinI: d.parts.map(p => p.pins.map((_, j) => (j ? -1e-3 : 1e-3))), netOfPoint };
}
const time = n => {
  const d = bigDoc(n);
  C.openDoc(d, null);
  S.readoutOverride.value = frameFor(C.doc.peek());
  const t0 = performance.now();
  const r = S.readings.value;
  const ms = performance.now() - t0;
  assert.equal(Object.keys(r).length, n + 1, 'every part but the ground has a reading');
  assert.equal(r.R5.i, 1e-3);
  return ms;
};

test('a readout of every part grows with the part count, not its square', () => {
  time(2000); // warm up
  const small = time(4000), big = time(16000);
  // quadratic: 16x the time for 4x the parts (about 1.5 s at 16,000 here); linear: about 4x
  assert.ok(big < 400, `16,000 parts took ${big.toFixed(0)} ms`);
  assert.ok(big / Math.max(small, 1) < 9, `4,000 parts ${small.toFixed(0)} ms, 16,000 parts ${big.toFixed(0)} ms`);
});
