// The JS fallback engine's triac fires only in the trigger quadrants of its `quadrants` list and has a holding current per
// direction (ui/src/engine/js/j6/prot.ts), as crates/bs-engine/tests/it/ext_prot.rs checks it for the Rust engine.
// Run: node --test ui/tests/js-triac-quadrants.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true, include: [] } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

/** Voltage across the triac behind 1 kOhm from `vm`, with `vg` behind 500 Ohm on the gate. */
function across(vm, vg, quadrants, rm = 1000, p = {}, pulse = false) {
  const nets = [['V1', 'vdc', { v: vm }, ['s', '0']], ['R1', 'res', { r: rm }, ['s', 'm']],
    pulse ? ['V2', 'vpwl', { points: [[0, 0], [1e-3, 0], [1.1e-3, vg], [2e-3, vg], [2.1e-3, 0]] }, ['q', '0']] : ['V2', 'vdc', { v: vg }, ['q', '0']], ['R2', 'res', { r: 500 }, ['q', 'g']],
    ['X1', 'triac', { igt: 0.01, ih: 0.015, vtm: 1.5, quadrants, ...p }, ['0', 'm', 'g']]];
  const parts = [], labels = [];
  nets.forEach(([id, type, p, ns], k) => {
    const pins = ns.map((_, j) => [8 * k, 4 * j]);
    parts.push({ id, type, pins, p });
    ns.forEach((n, j) => { if (n === '0') parts.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else labels.push({ name: n, at: pins[j] }); });
  });
  const e = new JsEngine();
  assert.deepEqual(e.load({ bsc: 1, name: 't', parts, wires: [], labels, probes: [], sim: { dt: 1e-5 } }).filter((x) => x.severity === 'error'), []);
  e.advance(5e-3, 5000);
  const f = e.frame();
  return Math.abs(f.nodeV[f.netOfPoint.get(labels.find((l) => l.name === 'm').at.join(','))]);
}

test('a triac fires only in the listed quadrants', () => {
  const quadrant = { 1: [100, 12], 2: [100, -12], 3: [-100, -12], 4: [-100, 12] };
  for (const list of ['23', '123', '1234']) {
    for (const [q, [vm, vg]] of Object.entries(quadrant)) {
      const v = across(vm, vg, list);
      assert.equal(v < 5, list.includes(q), `quadrants ${list}, quadrant ${q}: ${v} V`);
    }
  }
});

test('a triac at 6 mA stays on only in the direction whose holding current is lower', () => {
  const p = { ih: 0.009, ih_neg: 0.004 };
  assert.ok(across(10, -12, '123', 1500, p, true) > 9, 'MT2 positive goes off');
  assert.ok(across(-10, -12, '123', 1500, p, true) < 5, 'MT2 negative stays on');
});
