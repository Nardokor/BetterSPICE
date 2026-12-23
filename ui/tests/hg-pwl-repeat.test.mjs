// A repeating PWL (r=) ends every pass on its last point, as the first pass and ngspice do (bs-engine sources.rs pwl_local,
// crates/bs-engine/tests/pwl_repeat.rs every_pass_ends_on_the_last_point). From the second pass on the end used to read the
// value at r.
// Run: node --test ui/tests/hg-pwl-repeat.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { pwlLocal } = await vite.ssrLoadModule('/src/engine/sourcewave.ts');

test('every pass of a repeating PWL ends on the last point', () => {
  const pts = [[0, 0], [1e-4, 1], [2e-4, -0.5], [3e-4, 0.2]];
  for (let k = 0; k < 5; k++) {
    const t = 3.5e-4 + k * 2e-4;
    assert.ok(Math.abs(pwlLocal(t, pts, 5e-5, 1e-4) - 3e-4) < 1e-15, `end of pass ${k}`);
    assert.ok(Math.abs(pwlLocal(t + 1e-9, pts, 5e-5, 1e-4) - (1e-4 + 1e-9)) < 1e-15, `just after pass ${k}`);
  }
  // inside a pass and without a repeat: unchanged
  assert.ok(Math.abs(pwlLocal(4.5e-4, pts, 5e-5, 1e-4) - 2e-4) < 1e-15);
  assert.equal(pwlLocal(1, pts, 0, undefined), 1);
});
