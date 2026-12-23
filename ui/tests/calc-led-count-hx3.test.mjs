// Bug hunt HX3-6: the LED calculator's Advanced view with a huge "LEDs per string". 1e9 typed hung the window (no answer
// in 15 s): the placed-circuit Monte Carlo draws a Vf for every LED of the string, 3000 times. The Simple view already
// allows 1 to 50 LEDs (BUG-HF9); the Advanced view now does the same and says so.
// Run: node --test ui/tests/calc-led-count-hx3.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const M = await vite.ssrLoadModule('/src/calc/adv/led/model.ts');

test('a huge LED count is worked out at 50 LEDs, quickly, with a warning', () => {
  const t0 = Date.now();
  const r = M.ledSolve({ ...M.ledDefaults(), n: 2e5 });
  M.ledMcPlaced(r);
  const dt = Date.now() - t0;
  assert.ok(dt < 1500, `${dt} ms`);
  assert.equal(r.L.n, 50);
  assert.ok(M.ledWarn(r).some(w => /At most 50 LEDs/.test(w.t)));
});

test('a normal count keeps its numbers and has no such warning', () => {
  const a = M.ledDefaults();
  const r = M.ledSolve(a);
  assert.equal(r.L.n, a.n);
  assert.ok(!M.ledWarn(r).some(w => /At most 50 LEDs/.test(w.t)));
  // 0 or a fraction is a whole LED count
  assert.equal(M.ledSolve({ ...a, n: 0 }).L.n, 1);
  assert.equal(M.ledSolve({ ...a, n: 2.6 }).L.n, 3);
});
