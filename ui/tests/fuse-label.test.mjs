// A fuse's value label and its double-click agree (0.6.1): a rated fuse shows its rating ("1 A T") and the
// double-click edits that rating, a thermal fuse its opening temperature, the plain fuse its trip current
// (ui/src/editor/geometry.ts fuseValueKey, used by editor/menu.ts editPartValue).
// Run: node --test ui/tests/fuse-label.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const G = await vite.ssrLoadModule('/src/editor/geometry.ts');
const { engv } = await vite.ssrLoadModule('/src/engine/format.ts');
const fuse = (variant, p = {}) => ({ id: 'F1', type: 'fuse', variant, pins: [[4, 0], [4, 4]], p: { irated: 1, ...p } });
test('the value label and its double-click agree: a rated fuse edits its rating', () => {
  for (const v of ['veryfast', 'fast', 'slow', 'breaker']) {
    const f = fuse(v, { irated: 2, itrip: 3.8 });
    assert.equal(G.fuseValueKey(f), 'irated', v);
    assert.ok(G.valueText(f).startsWith(engv(f.p[G.fuseValueKey(f)], 'A')), `${v}: ${G.valueText(f)}`);
  }
  assert.equal(G.fuseValueKey({ variant: undefined }), 'itrip');
  assert.equal(G.valueText(fuse(undefined, { itrip: 3 })), engv(3, 'A'));
  assert.equal(G.fuseValueKey({ variant: 'thermal' }), 't_open');
  assert.equal(G.valueText(fuse('thermal', { t_open: 120 })), '120 °C');
});
