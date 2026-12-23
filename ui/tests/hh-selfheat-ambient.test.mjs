// Hunt HH (0.7.0): a self-heating regulator without `tamb` / `temp` starts at its own device temperature (25 C), so a
// vanishing thermal resistance leaves it exactly as the cold part (the JS engine took 27 C and ran it 2 K warm).
// Run: node --test ui/tests/hh-selfheat-ambient.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

function out(extra) {
  const pins = { V1: [[0, 0], [0, 4]], U1: [[8, 0], [8, 4], [8, 8]], RL: [[16, 0], [16, 4]] };
  const d = {
    bsc: 1, name: 't', wires: [], probes: [],
    parts: [
      { id: 'V1', type: 'vdc', pins: pins.V1, p: { v: 9 } }, { id: 'G1', type: 'gnd', pins: [[0, 4]] },
      { id: 'U1', type: 'reg', pins: pins.U1, p: { kind: 'ldo', vset: 3.3, vdo: 0.3, rout: 1, tc: 2000, ...extra } }, { id: 'G2', type: 'gnd', pins: [[8, 8]] },
      { id: 'RL', type: 'res', pins: pins.RL, p: { r: 20 } }, { id: 'G3', type: 'gnd', pins: [[16, 4]] },
    ],
    labels: [{ name: 'IN', at: [0, 0] }, { name: 'IN', at: [8, 0] }, { name: 'OUT', at: [8, 4] }, { name: 'OUT', at: [16, 0] }],
  };
  const e = new JsEngine();
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  e.advance(0.05, 5000);
  const f = e.frame();
  return f.nodeV[f.netOfPoint.get('16,0')];
}

test('a vanishing thermal resistance leaves a regulator at its own 25 C ambient (hunt HH3)', () => {
  const plain = out({}), tiny = out({ rth_ja: 1e-9 });
  // 2 K too warm was 3.3 V x 2000 ppm/K x 2 K = 13 mV
  assert.ok(Math.abs(plain - tiny) < 1e-6, `plain ${plain} vs rth 1e-9 ${tiny}`);
  assert.ok(Math.abs(out({ temp: 60 }) - out({ temp: 60, rth_ja: 1e-9 })) < 1e-6);
});

test('the Inspector shows the ambient default each kind uses (25 C for IC blocks, 27 C for semiconductors)', async () => {
  const { addP2Params } = await vite.ssrLoadModule('/src/panels/inspector/p2-params.ts');
  const t = { reg: [], ldo: [], vref: [], opamp: [], diode: [], npn: [] };
  addP2Params(t);
  for (const k of ['reg', 'ldo', 'vref', 'opamp']) assert.equal(t[k].find(d => d.key === 'tamb').def, 25, k);
  for (const k of ['diode', 'npn']) assert.equal(t[k].find(d => d.key === 'tamb').def, 27, k);
});
