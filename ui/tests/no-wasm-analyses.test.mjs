// OR2 A6: with the WASM engine failing to load, AC / DC sweep / noise / pole-zero / loop gain / tolerance have no JS path.
// They answer with one honest message (what needs WASM, why it did not load, what still runs) and not "fetch failed" or
// "The engine could not be loaded." Run: node --test ui/tests/no-wasm-analyses.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const W = await vite.ssrLoadModule('/src/engine/wasm.ts');
const P = await vite.ssrLoadModule('/src/panels/analysis/pool.ts');
const T = await vite.ssrLoadModule('/src/panels/analysis/toleranceRun.ts');

const doc = { bsc: 1, name: 't', wires: [[0, 4, 4, 4]], labels: [], probes: [], parts: [
  { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } }, { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } },
  { id: 'R2', type: 'res', pins: [[4, 0], [4, 4]], p: { r: 1000 } }, { id: 'G', type: 'gnd', pins: [[0, 4]] }] };

// In node the package's wasm cannot be fetched ("fetch failed"), the same failure as a blocked or missing wasm in a page.
const wasmLoads = await W.loadWasmModule().then(() => true, () => false);

test('the message names the analysis, the reason and what still runs', () => {
  const m = W.noWasmMessage('The AC analysis', new Error('fetch failed'));
  assert.match(m, /^The AC analysis needs the WASM engine, which did not load \(fetch failed\)\./);
  assert.match(m, /live view and the operating point still run/);
});

test('ac, dcSweep, noise, pz and loopgain calls say what is missing', { skip: wasmLoads && 'the WASM engine loads here' }, async () => {
  for (const [call, label] of [['ac', 'The AC analysis'], ['dcSweep', 'The DC sweep'], ['noise', 'The noise analysis'], ['pz', 'The pole-zero analysis'], ['loopgain', 'The loop-gain analysis']]) {
    await assert.rejects(P.runCall(call, [JSON.stringify(doc)]), e => { assert.ok(e.message.startsWith(`${label} needs the WASM engine, which did not load`), e.message); assert.doesNotMatch(e.message, /^fetch failed$/); return true; });
  }
});

test('the tolerance analysis says why it cannot run', { skip: wasmLoads && 'the WASM engine loads here' }, async () => {
  await assert.rejects(T.runTolerance({ setup: { mode: 'mc', n: 5 }, doc, progress() {} }), e => { assert.match(e.message, /^The tolerance analysis needs the WASM engine, which did not load/); return true; });
});
