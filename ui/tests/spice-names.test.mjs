// HX4-14: a source with ngspice's parameter names (PULSE td tr tf pw per, SIN / SFFM / AM vo va td fc) opens with them
// under BetterSPICE's names, as bs-engine reads them (params.rs SPICE_ALIASES): the Inspector, the labels and the JS
// fallback engine see the values, and Save writes the BetterSPICE names. The table is the engine's own JSON.
// Run: node --test ui/tests/spice-names.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); });
const N = await vite.ssrLoadModule('/src/engine/spiceNames.ts');
const D = await vite.ssrLoadModule('/src/editor/docops.ts');

test('the UI table is the engine table (crates/bs-engine/src/spice_aliases.json)', () => {
  const j = JSON.parse(readFileSync(path.join(here, '../../crates/bs-engine/src/spice_aliases.json'), 'utf8'));
  delete j._about;
  assert.deepEqual(N.SPICE_ALIASES, j);
});

test('a pulse and a sine written with ngspice names open with BetterSPICE names', () => {
  const d = D.normalizeDoc({ bsc: 1, name: 'x', parts: [
    { id: 'V1', type: 'vpulse', pins: [[0, 0], [0, 4]], p: { v1: 0, v2: 5, td: 1e-4, tr: 2e-5, tf: 3e-5, pw: 3e-4, per: 1e-3 } },
    { id: 'V2', type: 'vsin', pins: [[8, 0], [8, 4]], p: { vo: 1, va: 2, freq: 1000, td: 2e-4, theta: 100 } },
    { id: 'V3', type: 'vpulse', pins: [[16, 0], [16, 4]], p: { pw: 1e-3, width: 2e-6 } },
    { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000, td: 5 } },
  ], wires: [], labels: [], probes: [] });
  const p = id => d.parts.find(x => x.id === id).p;
  assert.deepEqual(p('V1'), { v1: 0, v2: 5, delay: 1e-4, rise: 2e-5, fall: 3e-5, width: 3e-4, period: 1e-3 });
  assert.deepEqual(p('V2'), { offset: 1, amp: 2, freq: 1000, delay: 2e-4, theta: 100 });
  // both names: the own name is kept and wins (the engine warns W_PARAM_KEY)
  assert.deepEqual(p('V3'), { pw: 1e-3, width: 2e-6 });
  // other types are not touched
  assert.deepEqual(p('R1'), { r: 1000, td: 5 });
});
