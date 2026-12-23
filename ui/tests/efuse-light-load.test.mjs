// An eFuse with a light load stays on past its current-limit timeout, the circuit of
// crates/bs-engine/tests/it/ext_power.rs. Run: node --test ui/tests/efuse-light-load.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true, include: [] } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');


for (const r of [1e3, 1e4, 1e6]) test(`5 V stays at a ${r} ohm load`, () => {
  const parts = [['V1', 'vdc', null, { v: 5 }, ['in', '0']], ['U1', 'loadsw', 'efuse', { ron: 0.07, t_rise: 1e-3, k_ilim: 51272, t_flt: 2e-3 }, ['in', 'out', 'in', 'il', '0']],
    ['RI', 'res', null, { r: 22100 }, ['il', '0']], ['RL', 'res', null, { r }, ['out', '0']]];
  const P = [], L = [];
  parts.forEach(([id, type, variant, q, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, ...(variant ? { variant } : {}), pins, p: q });
    nets.forEach((n, j) => { if (n === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: n, at: pins[j] }); });
  });
  const e = new JsEngine();
  assert.deepEqual(e.load({ bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [] }).filter(x => x.severity === 'error'), []);
  e.advance(2e-2, 2000);
  const f = e.frame(), v = f.nodeV[f.netOfPoint.get(L.find(l => l.name === 'out').at.join(','))];
  assert.ok(Math.abs(v - 5) < 0.01, `${v}`);
});
