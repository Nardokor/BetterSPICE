// The JS fallback engine's sparse LU (beta F18): ui/src/engine/js/solver.ts Lu keeps the pattern of A, the pivot orders and
// their fill from one factorization to the next and gives the bits of the dense LU (DenseLu, the algorithm it had before):
// the same pivots (the dense search's first largest entry), the same updates of every entry in the same order, the same
// sums in the solve. The engine tells it when the matrix is known zero outside the pattern (devices.ts stamp guard), and
// Lu.verify checks every factorization and solve against DenseLu bit for bit and every trusted matrix outside the pattern.
// Run: node --test ui/tests/js-sparse-lu-f18.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.join(here, '..', '..');
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { Lu, DenseLu } = await vite.ssrLoadModule('/src/engine/js/solver.ts');
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const F = await vite.ssrLoadModule('/src/editor/flatten.ts');

/** a deterministic random generator (mulberry32) */
function rng(seed) { let a = seed >>> 0; return () => { a = (a + 0x6d2b79f5) >>> 0; let t = a; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; }; }

/** Lu against DenseLu on one matrix: the same result, failing column, pivot order, every factor entry and the solution */
function same(lu, A, S, z, trusted = false) {
  const d = new DenseLu();
  const ok = lu.factor(A, S, trusted), okD = d.factor(A, S);
  assert.equal(ok, okD);
  if (!ok) { assert.equal(lu.failCol, d.failCol); return; }
  for (let r = 0; r < S; r++) {
    assert.equal(lu.perm[r], d.perm[r]);
    for (let k = 0; k < S; k++) assert.ok(Object.is(lu.M[lu.perm[r] * S + k], d.M[r * S + k]), `entry ${r},${k}`);
  }
  const x = new Float64Array(S), y = new Float64Array(S);
  lu.solve(z, x); d.solve(z, y);
  for (let k = 0; k < S; k++) assert.ok(Object.is(x[k], y[k]), `x ${k}`);
}

test('sparse LU = dense LU bit for bit over 4,000 MNA-like matrices whose values, pivots and nonzero positions change', () => {
  for (const S of [5, 12, 30]) {
    const rnd = rng(S * 7919), lu = new Lu();
    // a pattern: the diagonal, couplings in pairs (a conductance), a few unsymmetric entries (a controlled source) and
    // rows with a 1 (a voltage source branch)
    const pos = [];
    for (let i = 0; i < S; i++) pos.push([i, i]);
    for (let k = 0; k < 2 * S; k++) { const i = Math.floor(rnd() * S), j = Math.floor(rnd() * S); pos.push([i, j], [j, i]); }
    for (let k = 0; k < S / 3; k++) pos.push([Math.floor(rnd() * S), Math.floor(rnd() * S)]);
    let extra = [];
    // the values move a little from one matrix to the next (Newton iterations, steps), now and then one by 1e3 (a part
    // switching), which moves pivots
    const base = pos.map(() => (rnd() - 0.5) * 10 ** Math.floor(rnd() * 6 - 3));
    for (let it = 0; it < 1333; it++) {
      const A = new Float64Array(S * S), z = new Float64Array(S);
      if (rnd() < 0.1) base[Math.floor(rnd() * base.length)] *= rnd() < 0.5 ? 1e3 : 1e-3;
      pos.forEach(([i, j], k) => { A[i * S + j] += base[k] * (1 + 0.01 * (rnd() - 0.5)); });
      // now and then a value of exactly zero, a new position (once, then it stays), equal entries (the first of equals is
      // the pivot), a row of zeros (singular) or a NaN
      if (rnd() < 0.1) A[pos[Math.floor(rnd() * pos.length)][0] * S + pos[Math.floor(rnd() * pos.length)][1]] = 0;
      if (rnd() < 0.02) extra.push([Math.floor(rnd() * S), Math.floor(rnd() * S)]);
      for (const [i, j] of extra) A[i * S + j] += rnd() - 0.5;
      if (rnd() < 0.05) { const j = Math.floor(rnd() * S), a = Math.floor(rnd() * S), b = Math.floor(rnd() * S); A[a * S + j] = 2; A[b * S + j] = -2; }
      if (rnd() < 0.01) { const i = Math.floor(rnd() * S); for (let k = 0; k < S; k++) A[i * S + k] = 0; }
      if (rnd() < 0.003) A[Math.floor(rnd() * S * S)] = NaN;
      for (let i = 0; i < S; i++) z[i] = rnd() - 0.5;
      same(lu, A, S, z);
    }
    assert.ok(lu.stats.sparse + lu.stats.switched > 0, `S ${S}: the kept pattern was used (${JSON.stringify(lu.stats)})`);
  }
});

test('a trusted factorization (the matrix known zero outside the pattern) gives the same bits, and Lu.verify catches a matrix that is not', () => {
  const S = 4, lu = new Lu();
  const A = Float64Array.from([4, 1, 0, 0, 1, 5, 2, 0, 0, 2, 6, 3, 0, 0, 3, 7]), z = Float64Array.from([1, 2, 3, 4]);
  same(lu, A, S, z);
  same(lu, A, S, z, true);
  assert.equal(lu.stats.trusted, 1);
  const B = A.slice(); B[3] = 0.5; // outside the pattern
  Lu.verify = true;
  try { assert.throws(() => lu.factor(B, S, true), /outside the pattern/); } finally { Lu.verify = false; }
  same(lu, B, S, z); // checked: the pattern grows
});

/** an example as LV-JS1 runs it, with Lu.verify on: every factorization and solve of the run compared with DenseLu */
function runVerified(f, steps) {
  const doc0 = JSON.parse(fs.readFileSync(path.join(root, f), 'utf8'));
  const doc = F.hasSheets(doc0) ? F.flatten(doc0).doc : F.withAuxLabels(doc0);
  const js = new JsEngine();
  js.load(doc);
  js.setDt(doc0.sim?.dt > 0 ? doc0.sim.dt : 1e-6);
  let n = 0;
  js.onStep = () => { n++; };
  Lu.verify = true;
  try { while (n < steps) { const r = js.advance(js.frame().t + 50 * (doc0.sim?.dt || 1e-6), 1e9); if (r.halted) break; } } finally { Lu.verify = false; }
  return { n, stats: js.lu.stats };
}

test('the engine on the sparse LU and the stamp guard: switching converters, a regulator loop, logic and an oscillator run with every factorization and solve equal to the dense LU', () => {
  for (const [f, steps] of [['examples/discrete-switching-regulators/full-bridge-voltage-mode-regulator.bsc', 3000], ['examples/transformers/push-pull-tapped-secondary-two-outputs.bsc', 3000],
    ['examples/transistor-amplifiers/bjt-schmitt-trigger.bsc', 2000], ['examples/discrete-data-converters/tracking-adc-up-down-counter.bsc', 2000], ['examples/oscillators/opamp-relaxation.bsc', 2000]]) {
    const { n, stats } = runVerified(f, steps);
    assert.ok(n >= steps, `${f}: ${n} steps`);
    // most factorizations go along a kept pivot order with the matrix known zero outside the pattern from the stamps
    assert.ok(stats.trusted > stats.dense + stats.denseFrom, `${f}: ${JSON.stringify(stats)}`);
  }
});
