// Bug hunt HX3 round 2: docs/AGENT_API.md lists the error codes agents see. -32001 was documented only as "not
// authenticated", but the window also answers -32001 when the user pressed Take over. The code stays (agents rely on
// it); the doc names both and how to tell them apart (data.reason "took_over", data.retry_s), and the window sends that data.
//
// Item 3.7: the old test checked the refusal with a regex over `bridge.ts` (and a second regex over the doc). The bridge
// half now runs the bridge itself: Take over is pressed through the real `takeOver()`, and an agent request
// (`callAsAgent`, the same entry the console and the relay use) must come back refused with -32001 + data.reason/data.retry_s;
// a read-only request must still answer, and once the block has run out the same request must work again. The docs test
// stays (docs consistency: there is no code to run for a Markdown file; W73's survey lists it as a lint exception).
// Run: node --test ui/tests/agent-api-takeover-hx3.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

// the browser stand-in the bridge reads at import; no __TAURI_INTERNALS__: the page is a plain browser, so the bridge
// starts no relay and no Tauri listener
const noop = () => {};
const stub = () => new Proxy(function () {}, { get: (t, k) => (k === Symbol.toPrimitive ? () => '' : k === 'style' ? {} : stub()), apply: () => stub(), set: () => true });
if (!globalThis.window) {
  globalThis.window = globalThis;
  Object.assign(globalThis, { addEventListener: noop, removeEventListener: noop, document: stub(), localStorage: { getItem: () => null, setItem: noop, removeItem: noop }, sessionStorage: { getItem: () => null, setItem: noop }, matchMedia: () => ({ matches: false, addEventListener: noop }), requestAnimationFrame: noop,
    location: { hostname: 'example.com', search: '', href: 'http://example.com/', hash: '', pathname: '/', origin: 'http://example.com', protocol: 'http:' }, performance });
}
const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.join(here, '..', '..');
const doc = fs.readFileSync(path.join(root, 'docs', 'AGENT_API.md'), 'utf8');

const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); setTimeout(() => process.exit(), 500).unref(); });
const load = f => vite.ssrLoadModule(f);
const ui = await load('/src/state/ui.ts');
const bridge = await load('/src/agent/bridge.ts');

test('the Take over refusal the window sends is -32001 with data.reason took_over and data.retry_s', async () => {
  ui.agentPresence.value = null;
  ui.takeOver();
  assert.ok(ui.isAIBlocked(), 'Take over blocks AI edits');
  const r = await bridge.callAsAgent('add_part', { type: 'res', pins: [[0, 0], [4, 0]], p: { r: 100 } }, 'claude');
  assert.ok(r.error, `an AI edit while the user holds Take over is refused: ${JSON.stringify(r)}`);
  assert.equal(r.error.code, -32001, 'agents branch on -32001');
  assert.match(r.error.message, /^user took over: add_part refused, retry in \d+ s or ask the user\.$/);
  assert.deepEqual(r.error.data, { reason: 'took_over', retry_s: r.error.data.retry_s });
  assert.equal(typeof r.error.data.retry_s, 'number');
  assert.ok(Number.isInteger(r.error.data.retry_s) && r.error.data.retry_s >= 1 && r.error.data.retry_s <= ui.TAKE_OVER_MS / 1000, `retry_s: ${r.error.data.retry_s}`);

  // read-only queries still answer while the user has taken over (agents read what the user is doing)
  const read = await bridge.callAsAgent('get_circuit', {}, 'claude');
  assert.equal(read.error, undefined, `a read-only request answers: ${JSON.stringify(read).slice(0, 200)}`);
  assert.ok(read.result && typeof read.result === 'object');

  // the block is a deadline: after it the same request goes through (no stale refusal)
  ui.aiBlockedUntil.value = Date.now() - 1;
  assert.equal(ui.isAIBlocked(), false);
  const after = await bridge.callAsAgent('add_part', { type: 'res', pins: [[0, 0], [4, 0]], p: { r: 100 } }, 'claude');
  assert.equal(after.error, undefined, `after the block the edit runs: ${JSON.stringify(after).slice(0, 300)}`);
  assert.ok(after.result, 'add_part answered');
});

test('the Errors section documents both meanings of -32001 and how to tell them apart', () => {
  const errs = doc.slice(doc.indexOf('## Errors'), doc.indexOf('\n## ', doc.indexOf('## Errors') + 5));
  const i = errs.indexOf('`-32001`');
  assert.ok(i >= 0);
  const item = errs.slice(i, errs.indexOf('`-32002`'));
  assert.match(item, /not authenticated/);
  assert.match(item, /Take over/);
  assert.match(item, /user took over:/);
  assert.match(item, /"reason": "took_over"/);
  assert.match(item, /retry_s/);
});

