// HX4-6: File > Open in the desktop app put every file the dialog returned on the recent files list (Rust open_file did
// it before the window parsed the file), so garbage, empty, other-version and damaged files filled the list and pushed
// real circuits off it. Now open_file only reads, and the window adds the file once the circuit has opened.
// Run: node --test ui/tests/open-recent-only-opened.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));

const calls = [];
let next = null;
globalThis.window = globalThis;
const store = new Map();
globalThis.localStorage = { getItem: k => (store.has(k) ? store.get(k) : null), setItem: (k, v) => { store.set(k, String(v)); }, removeItem: k => { store.delete(k); }, get length() { return store.size; }, key: i => [...store.keys()][i] ?? null };
globalThis.__TAURI_INTERNALS__ = {
  transformCallback() { return 1; }, unregisterCallback() {},
  async invoke(cmd, args) {
    calls.push([cmd, args]);
    if (cmd === 'open_file') return next;
    if (cmd === 'add_recent') return null;
    return null;
  },
};
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); });
const F = await vite.ssrLoadModule('/src/editor/file.ts');

const good = JSON.stringify({ bsc: 1, name: 'ok', parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } }, { id: 'G', type: 'gnd', pins: [[0, 0]] }], wires: [], labels: [], probes: [] });
const recentAdds = () => calls.filter(c => c[0] === 'add_recent').map(c => c[1].path);

test('HX4-6: a file that does not open stays off the recent list; one that opens goes on it', async () => {
  for (const [name, text] of [['garbage.bsc', 'garbage{'], ['empty.bsc', ''], ['wrongver.bsc', '{"bsc": 7, "parts": []}'], ['badpart.bsc', '{"bsc":1,"parts":[{"id":"R1","type":"res","pins":"x"}]}']]) {
    next = { path: 'C:/x/' + name, text };
    assert.equal(await F.openFile(), false, name);
  }
  assert.deepEqual(recentAdds(), [], 'no failed open on the list');
  next = { path: 'C:/x/good.bsc', text: good };
  assert.equal(await F.openFile(), true);
  await new Promise(r => setTimeout(r, 10));
  assert.deepEqual(recentAdds(), ['C:/x/good.bsc']);
});
