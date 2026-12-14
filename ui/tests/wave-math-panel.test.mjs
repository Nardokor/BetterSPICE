// The Math panel's expressions (ui/src/panels/analysis/mathExpr.ts) against closed forms: d/dt on non-uniform steps
// (the engine's second-order derivative, exact for a parabola), the integral, a product's unit (V x A = W), and the
// plain-words error for a signal the run does not have.
// Run: node --test ui/tests/wave-math-panel.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { register } from 'node:module';
register('./ts-hooks.mjs', import.meta.url);
const { evaluate } = await import('../src/panels/analysis/mathExpr.ts');

const t = [0, 1e-3, 3e-3, 4e-3, 7e-3, 7.5e-3];
const sq = { name: 'V(OUT)', unit: 'V', values: t.map(x => 1e3 * x * x) };
const cur = { name: 'I(RF)', unit: 'A', values: t.map(() => 2e-3) };
const env = { t, sigs: [sq, cur] };

test('d/dt of a parabola on uneven steps is exact (engine derivative), unit V/s', () => {
  const r = evaluate('d/dt(V(OUT))', env);
  t.forEach((x, i) => assert.ok(Math.abs(r.values[i] - 2e3 * x) < 1e-9, `at ${x}: ${r.values[i]}`));
  assert.equal(r.unit, 'V/s');
});

test('integral of a constant current is linear, unit A·s', () => {
  const r = evaluate('integ(I(RF))', env);
  t.forEach((x, i) => assert.ok(Math.abs(r.values[i] - 2e-3 * x) < 1e-15));
  assert.equal(r.unit, 'A·s');
});

test('V x A is power in W', () => {
  const r = evaluate('V(OUT)*I(RF)', env);
  assert.equal(r.unit, 'W');
  assert.ok(Math.abs(r.values[4] - 1e3 * 49e-6 * 2e-3) < 1e-15);
});

test('an unknown signal says what the run has', () => {
  assert.throws(() => evaluate('V(OUTT)', env), /V\(OUT\)/);
});

const { rowsToDoc, rowsFromDoc } = await import('../src/panels/analysis/mathExpr.ts');

test('math rows round-trip through the .bsc file; a file without them loads none', () => {
  const rows = [
    { id: 7, n: 1, expr: 'd/dt(V(OUT))', colour: 'var(--tr3)', on: true },
    { id: 9, n: 2, expr: 'V(OUT)*I(RF)', colour: 'var(--tr4)', on: false },
  ];
  const doc = JSON.parse(JSON.stringify({ bsc: 1, name: 'x', math: rowsToDoc(rows) }));
  assert.deepEqual(doc.math, [{ expr: 'd/dt(V(OUT))', colour: 'var(--tr3)' }, { expr: 'V(OUT)*I(RF)', colour: 'var(--tr4)', on: false }]);
  const back = rowsFromDoc(doc.math, 1);
  assert.deepEqual(back.map(r => [r.n, r.expr, r.colour, r.on]), rows.map(r => [r.n, r.expr, r.colour, r.on]));
  assert.deepEqual(rowsFromDoc(undefined), []);
  assert.deepEqual(rowsFromDoc({ bad: 1 }), []);
});

test('avg and dB are the engine operators; rms with one argument is the engine running RMS', () => {
  const tt = [0, 1, 2, 4], c = { name: 'V(A)', unit: 'V', values: [2, 2, 2, 2] }, e2 = { t: tt, sigs: [c] };
  const av = evaluate('avg(V(A))', e2); assert.deepEqual([...av.values], [2, 2, 2, 2]); assert.equal(av.unit, 'V');
  const db = evaluate('dB(V(A))', e2); assert.ok(Math.abs(db.values[0] - 20 * Math.log10(2)) < 1e-12); assert.equal(db.unit, 'dB');
  const r = evaluate('rms(V(A))', e2); assert.ok([...r.values].every(x => Math.abs(x - 2) < 1e-12));
  const w = evaluate('rms(V(A), 1)', e2); assert.ok([...w.values].every(x => Math.abs(x - 2) < 1e-12));
});

test('a dB trace auto-scales without its -400 dB floor points; a math trace gets a pane of its own', async () => {
  const { fitRange } = await import('../src/panels/analysis/fit.ts');
  const { planPanes } = await import('../src/panels/analysis/view-options.ts');
  const r = fitRange([{ unit: 'dB', values: [-400, -6, 0, -3] }], [0, 1, 2, 3], null);
  assert.ok(r[0] > -10 && r[1] < 2, String(r));
  const v = (name, own) => ({ name, unit: 'V', values: [0, 1], ...(own ? { own: true } : {}) });
  const panes = planPanes([v('OUT'), v('IN'), v('M1', true), v('M2', true)], { split: true });
  assert.equal(panes.length, 3);
});

test('xy(a, b) is the engine curve: b against a in sample order, with both units', () => {
  const tt = [0, 1, 2, 3], a = { name: 'V(IN)', unit: 'V', values: [0, 1, 0, -1] }, b = { name: 'V(OUT)', unit: 'V', values: [0, 2, 0, -2] };
  const r = evaluate('xy(V(IN), V(OUT))', { t: tt, sigs: [a, b] });
  assert.deepEqual([...r.xy.x], [0, 1, 0, -1]); assert.deepEqual([...r.xy.y], [0, 2, 0, -2]);
  assert.equal(r.xy.xName, 'V(IN)'); assert.equal(r.unit, 'V vs V');
  assert.throws(() => evaluate('xy(V(IN), V(OUT))*2', { t: tt, sigs: [a, b] }));
});

// Report WkuqQ6SWpL (1.2.0): the live scope's probes are named by their labels ("V V3 pin 1"), and the field offers
// V(V3 PIN 1). Pasting the offer gave "Unknown signal V(V3PIN1)": the words of the name lost their spaces. A probe the
// user named (INP) answers to that name too.
test('a probe name with spaces, as the field offers it, and the probe\'s own name', () => {
  const tt = [0, 1e-3, 2e-3];
  const inp = { name: 'V V3 pin 1', shown: 'INP', unit: 'V', values: [0.4, 0.3, 0.2] };
  const inn = { name: 'V V3 pin 1 2', shown: 'INN', unit: 'V', values: [0.2, 0.25, 0.1] };
  const e = { t: tt, sigs: [inp, inn] };
  const want = [0.2, 0.05, 0.1];
  const near = (r) => r.values.every((v, i) => Math.abs(v - want[i]) < 1e-12);
  assert.ok(near(evaluate('V(V3 PIN 1) - V(V3 PIN 1 2)', e)), 'the offered names, pasted');
  assert.ok(near(evaluate('V(v3  pin 1)-V(V3 pin 1 2)', e)), 'case and repeated spaces do not matter');
  assert.ok(near(evaluate('V(INP) - V(INN)', e)), 'the probe\'s own names');
  assert.ok(near(evaluate('INP - INN', e)), 'bare own names');
  assert.equal(evaluate('V(INP)', e).unit, 'V');
  assert.throws(() => evaluate('V(V3 PIN 3)', e), /Unknown signal V\(V3 PIN 3\)/);
  // V(A, B) still splits at the comma, with no stray space
  const d = evaluate('V(INP, INN)', e);
  assert.ok(d.values.every((v, i) => Math.abs(v - want[i]) < 1e-12), 'V(A, B)');
});
