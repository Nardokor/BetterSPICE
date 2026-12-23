// BRK-02: a circuit file or clipboard text with huge coordinates froze the window for 10 to 60 s and then failed with
// "Map maximum size exceeded". Loading now refuses them at once, naming the part or wire.
// Run: node --test ui/tests/load-bounds.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');

const doc = o => ({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [], ...o });
const res = (id, a, b) => ({ id, type: 'res', pins: [a, b], p: { r: 1 } });

const bad = [
  ['wire', doc({ wires: [[0, 0, 4, 0], [0, 0, 1e9, 0]] }), /Wire 2.*outside/],
  ['part pin', doc({ parts: [res('R7', [0, 0], [1e300, 1e300])] }), /Part R7.*outside/],
  ['label', doc({ labels: [{ name: 'OUT', at: [0, -5e6] }] }), /Label OUT.*outside/],
  ['bus', doc({ buses: [[0, 0, 0, 1e7]] }), /Bus 1.*outside/],
  ['probe', doc({ probes: [{ label: 'P1', at: [2e6, 0] }] }), /Probe P1.*outside/],
  ['power flag', doc({ power: [{ net: 'VCC', at: [1e8, 0] }] }), /VCC.*outside/],
  ['graphic', doc({ graphics: [{ kind: 'text', at: [0, 1e12], text: 'x' }] }), /Graphic 1.*outside/],
  ['sheet', doc({ sheets: [{ id: 'S1', at: [0, 0], size: [1e9, 4], pins: [] }] }), /Sheet S1.*outside/],
  ['inside a sheet', doc({ sheets: [{ id: 'S1', at: [0, 0], size: [4, 4], pins: [], doc: doc({ wires: [[0, 0, 1e9, 0]] }) }] }), /Sheet S1.*Wire 1.*outside/],
];
for (const [name, d, re] of bad) {
  test(`refused at once: huge ${name}`, () => {
    const t0 = performance.now();
    assert.throws(() => D.normalizeDoc(d), re);
    assert.ok(performance.now() - t0 < 100, 'refused in under 100 ms');
  });
}

test('ordinary big boards still load (the largest example reaches 116)', () => {
  const d = D.normalizeDoc(doc({ parts: [res('R1', [-90000, 0], [90000, 0])], wires: [[-90000, 0, -89990, 0], [0, 0, 0, 100000]] }));
  assert.equal(d.parts.length, 1);
});

test('an edit that draws or moves out of the area is rejected and leaves the circuit as it was', async () => {
  const C = await vite.ssrLoadModule('/src/state/circuit.ts');
  C.openDoc(doc({ parts: [res('R1', [0, 0], [4, 0])] }), null);
  const before = C.root.peek();
  const t0 = performance.now();
  assert.equal(C.applyOps([{ op: 'wire', a: [0, 0], b: [1e9, 0] }], 'ai:test'), null);
  assert.equal(C.applyOps([{ op: 'move', ids: ['R1'], dx: 1e12, dy: 0 }], 'ai:test'), null);
  assert.ok(performance.now() - t0 < 200);
  assert.equal(C.root.peek(), before);
  assert.match(C.docDiags.peek().at(-1).message, /outside the drawing area/);
});
