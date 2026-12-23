// The honest numbers of a run's progress line (ui/src/panels/analysis/timeLeft.ts, runStep.ts). Run: node --test ui/tests/time-left.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { showPct, barFrac, wrapGuess, timeLeft } = await vite.ssrLoadModule('/src/panels/analysis/timeLeft.ts');
const { runStep } = await vite.ssrLoadModule('/src/panels/analysis/runStep.ts');

test('the percent is rounded down and held under 100 while the work goes on', () => {
  assert.equal(showPct(99.6), 99);
  assert.equal(showPct(100), 99);
  assert.equal(showPct(47.9), 47);
  assert.equal(barFrac(1), 0.99);
  assert.equal(runStep({ ngspice: false }, 99.5, null).frac, 0.99);
});

test('the time left includes the wrap-up, measured on the last run', () => {
  const base = { secs: 26, simulating: true, wrapping: false, total: 27, lowerBound: false, wrapMeasured: 8 };
  const l = timeLeft(base);
  assert.equal(Math.round(l.s), 9);          // the audit: "1 s left" when 9 s remained
  assert.equal(l.atLeast, false);
  // never run before: only a lower bound
  assert.equal(timeLeft({ ...base, wrapMeasured: null }).atLeast, true);
  // past the projected end and still simulating: nothing true to say
  assert.equal(timeLeft({ ...base, secs: 30 }), null);
  // a wrap-up scales with the steps
  assert.equal(wrapGuess({ s: 8, steps: 1000 }, 2000), 16);
  assert.equal(wrapGuess(null, 10), null);
});

test('while the result is received the left time comes from the rate of the bytes', () => {
  const l = timeLeft({ secs: 30, simulating: false, wrapping: true, total: null, lowerBound: false, wrapAt: 26, recvAt: 27, done: 100, bytes: 400, wrapMeasured: null });
  assert.equal(Math.round(l.s), 9);          // 300 more at 100 per 3 s
  assert.equal(l.atLeast, true);              // reading and drawing follow, not yet timed
  assert.equal(timeLeft({ secs: 28, simulating: false, wrapping: true, total: null, lowerBound: false, wrapAt: 26, recvAt: 27, done: 1, bytes: 400, wrapMeasured: null }), null);
});
