// OR2 A5: the JS fallback engine took a source frequency above 1e15 Hz that the WASM engine refuses, and then stalled at
// t = 1e-15 s with no diagnostic. It now refuses it at load with the WASM engine's wording (crates/bs-engine/src/params.rs).
// Run: node --test ui/tests/js-source-freq-range.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const mk = (type, p) => ({ bsc: 1, name: 'h', wires: [[0, 4, 4, 4]], labels: [], probes: [], parts: [
  { id: 'V1', type, pins: [[0, 0], [0, 4]], p }, { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } },
  { id: 'R2', type: 'res', pins: [[4, 0], [4, 4]], p: { r: 1000 } }, { id: 'G', type: 'gnd', pins: [[0, 4]] }] });
const load = doc => new JsEngine().load(structuredClone(doc)).filter(d => d.severity === 'error');

for (const [type, p] of [['vsquare', { vlo: 0, vhi: 5 }], ['vsin', { amp: 1 }], ['vfunc', { vpp: 1 }]]) {
  test(`${type}: a frequency above 1e15 Hz is refused with the WASM wording`, () => {
    for (const f of [1e16, 1e300]) {
      const errs = load(mk(type, { ...p, freq: f }));
      assert.equal(errs.length, 1, JSON.stringify(errs));
      assert.equal(errs[0].code, 'E_PARAM');
      assert.match(errs[0].message, /^V1 parameter freq = 1e\d+ is out of range\. Allowed values: 0 to 1e15\.$/);
    }
  });
  test(`${type}: 1e15 Hz and ordinary frequencies still load`, () => {
    for (const f of [1e3, 1e12, 1e15]) assert.deepEqual(load(mk(type, { ...p, freq: f })), []);
  });
}
