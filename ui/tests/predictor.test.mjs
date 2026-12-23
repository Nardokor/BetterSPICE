// The Newton predictor toggle (ui/src/state/predictor.ts): off by default, and the one-line note a run made with it
// shows, from the measured numbers. Run: node --test ui/tests/predictor.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const P = await vite.ssrLoadModule('/src/state/predictor.ts');

test('the predictor is off until the user turns it on', () => {
  assert.equal(P.predictorOn.value, false);
});

test('the note is one line with the speed-up and both differences', () => {
  const m = { ...P.PREDICTOR_MEASURED, speedup: 1.2, maxDiff: 0.012, typDiff: 3e-5 };
  const n = P.predictorNote(m);
  assert.equal(n, 'Newton predictor on: about 1.2x faster, results differ from the exact run by up to 1 % (typically 0.003 %)');
  assert.ok(!/[;!—\n]/.test(n),'plain text: no semicolon, exclamation mark, em dash or line break');
  // a median speed-up under 1.05 is not called faster
  const slow = P.predictorNote({ ...m, speedup: 1.0, best: 1.55, typDiff: 2.3e-8 });
  assert.equal(slow, 'Newton predictor on: not faster on most circuits (up to 1.55x), results differ from the exact run by up to 1 % (typically under 0.001 %)');
  const d = P.predictorDetail({ ...m, board: 1.14, finalMax: 0.004, pointMax: 0.94 });
  assert.equal(d, 'Starts each step from an extrapolated point. 1.2x faster in the median, signals within 1 % of exact.');
  assert.ok(!/[;!—]/.test(d));
});

test('the note uses the measured constants by default', () => {
  const m = P.PREDICTOR_MEASURED;
  assert.ok(m.speedup > 0 && m.best >= m.speedup && m.maxDiff > 0 && m.typDiff > 0 && m.typDiff <= m.maxDiff);
  assert.equal(P.predictorNote(), P.predictorNote(m));
});
