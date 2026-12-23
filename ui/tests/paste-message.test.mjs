// BRK-12: Ctrl+V of text that is not a circuit did nothing and said nothing. It now says what the clipboard held.
// Run: node --test ui/tests/paste-message.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const U = await vite.ssrLoadModule('/src/state/ui.ts');

const clip = text => Object.defineProperty(globalThis, 'navigator', { value: { clipboard: { readText: async () => { if (text instanceof Error) throw text; return text; } } }, configurable: true });
const last = () => U.toasts.peek().at(-1)?.text ?? '';
const fresh = () => { U.toasts.value = []; C.openDoc({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] }, null); };

for (const [name, text, re] of [
  ['plain text', 'hello world', /not a BetterSPICE circuit or parts/],
  ['JSON of another shape', '{"a":1}', /not a BetterSPICE circuit or parts/],
  ['a web page', '<html></html>', /not a BetterSPICE circuit or parts/],
  ['an empty clipboard', '', /clipboard is empty/],
]) {
  test(`pasting ${name} says so`, async () => {
    fresh(); clip(text);
    assert.deepEqual(await C.pasteFromSystem([5, 5]), []);
    assert.match(last(), re);
  });
}
test('a clipboard that cannot be read says so', async () => {
  fresh(); clip(new Error('denied'));
  assert.deepEqual(await C.pasteFromSystem([5, 5]), []);
  assert.match(last(), /could not read the clipboard/i);
});
test('a circuit on the clipboard still pastes, with no complaint', async () => {
  fresh(); clip(JSON.stringify({ bsc: 1, name: 'c', parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1 } }], wires: [], labels: [], probes: [] }));
  const ids = await C.pasteFromSystem([10, 10]);
  assert.equal(ids.length, 1);
  assert.equal(U.toasts.peek().length, 0);
});
