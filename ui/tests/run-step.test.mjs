// A Simulate run shows as numbered steps, each with its own progress, from start to the drawn result
// (ui/src/panels/analysis/AnalysisView.tsx runStep). Run: node --test ui/tests/run-step.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { runStep, reachedStep, applyProgress } = await vite.ssrLoadModule('/src/panels/analysis/runStep.ts');

test('an ngspice run goes through 6 steps, with counts and percentages where there are some', () => {
  const ng = (o, pct = null, phase = null) => runStep({ ngspice: true, status: '', ...o }, pct, phase);
  assert.deepEqual([ng({ prep: { step: 1, label: 'x', done: 0, total: 0 } }).step, ng({ prep: { step: 1, label: 'x', done: 0, total: 0 } }).steps], [1, 6]);
  const m = ng({ prep: { step: 2, label: 'x', done: 3, total: 12 } });
  assert.equal(m.label, 'Finding the vendor models'); assert.equal(m.frac, 0.25); assert.equal(m.detail, '3 of 12');
  assert.equal(ng({ prep: { step: 3, label: 'x', done: 0, total: 0 } }).label, 'Loading the netlist into ngspice');
  assert.equal(ng({ status: 'op' }).step, 4);
  const sim = ng({ status: 'tran: 37%' }, 37);
  assert.equal(sim.step, 5); assert.ok(sim.simulating); assert.equal(sim.frac, 0.37);
  assert.equal(ng({ wrap: 'packing the result' }, 100).step, 6);
  const rx = ng({ engineDone: true }, 100, { label: 'receiving the result', done: 300e6, total: 1200e6 });
  assert.equal(rx.step, 6); assert.equal(rx.frac, 0.25); assert.match(rx.detail, /receiving the result, 300 of 1,200 MB/);
  assert.equal(ng({ engineDone: true }, 100, { label: 'drawing the result' }).detail, 'drawing the result');
});

test('the built-in engine has 4 steps; a full bar is never left on "Simulating"', () => {
  const be = (pct, o = {}, phase = null) => runStep({ ngspice: false, status: '', ...o }, pct, phase);
  assert.equal(be(null).label, 'Preparing the circuit');
  assert.equal(be(0).label, 'Finding the operating point');
  assert.equal(be(50).step, 3);
  const done = be(100);
  assert.equal(done.step, 4); assert.equal(done.label, 'Wrapping up'); assert.ok(!done.simulating);
});

// The progress replies (simulate_progress) of the UC3843 boost Simulate in the real exe (vendor model, accurate mode):
// the vendor text and the converted text both fail the operating point, so the run loads the netlist into ngspice a
// third time, from 0 V (bs-models simulate_accurate_tapped); at the end ngspice says "--ready--" with no percentage.
// Each reply goes through the window's poll (state.ts) as it does in the app.
const UC3843 = [
  { prep: { step: 1, label: 'reading the circuit', done: 0, total: 0 }, status: '', percent: null },
  { prep: { step: 2, label: 'finding the vendor models', done: 1, total: 1 }, status: '', percent: null },
  { prep: { step: 4, label: 'finding the operating point', done: 0, total: 0 }, status: 'op', percent: null },
  { prep: { step: 4, label: 'finding the operating point', done: 0, total: 0 }, status: 'optran', percent: null },
  { prep: { step: 3, label: 'loading the netlist into ngspice', done: 0, total: 0 }, status: '', percent: null },
  { prep: { step: 4, label: 'finding the operating point', done: 0, total: 0 }, status: 'op', percent: null },
  { prep: { step: 3, label: 'loading the netlist into ngspice', done: 0, total: 0 }, status: 'tran', percent: null },
  { status: 'tran: 0.8%', percent: 0.8 },
  { status: 'tran: 80.7%', percent: 80.7 },
  { prep: { step: 3, label: 'loading the netlist into ngspice', done: 0, total: 0 }, status: '--ready--', percent: null },
  { status: '', percent: 100, wrap: 'packing the result' },
];

test('an ngspice run that loads the netlist again (a retry) or ends on --ready-- never shows an earlier step', () => {
  let s = { ngspice: true, status: '', percent: null };
  const shown = [];
  for (const p of UC3843) {
    s = { ...s, prep: null, wrap: null, ...p };
    s = { ...s, reached: reachedStep(s, s.percent, null) };
    shown.push(runStep(s, s.percent, null).step);
  }
  assert.deepEqual(shown, [1, 2, 4, 4, 4, 4, 4, 5, 5, 5, 6]);
  // the step held while the netlist loads again is the operating point, the one after the transient is Simulating
  s = { ngspice: true, status: '', percent: null, reached: 4, prep: { step: 3, label: 'x', done: 0, total: 0 } };
  assert.equal(runStep(s, null, null).label, 'Finding the operating point');
  s = { ngspice: true, status: '--ready--', percent: null, reached: 5, prep: { step: 3, label: 'x', done: 0, total: 0 } };
  const r = runStep(s, null, null);
  assert.equal(r.label, 'Simulating'); assert.equal(r.frac, null);
  // without a step reached before (a fresh run) the steps are as they were
  assert.equal(runStep({ ngspice: true, status: '', prep: { step: 3, label: 'x', done: 0, total: 0 } }, null, null).step, 3);
});

test('a built-in engine run keeps its steps: a later run of the same Simulate (a start-up kick) may show Simulating again', () => {
  // the held step applies to the preparation only: Simulating and Wrapping up are shown as they come
  const be = { ngspice: false, status: '', reached: 4 };
  assert.equal(runStep(be, 40, null).step, 3);
  assert.equal(runStep(be, null, null).step, 3);
  assert.equal(runStep({ ...be, reached: 2 }, null, null).step, 2);
});

// beta F20: the flyback example in the real exe read "Step 6 of 6: Wrapping up · reading the results" from its first
// poll at 15 % to the end. A busy reply without a size (bs_ngspice sends one only from 3 % of the transient and 1000
// points) fell into the branch for a finished engine.
test('a busy reply keeps the run on Simulating, only a reply that is not busy wraps up', () => {
  let s = { percent: null, status: '', ngspice: false };
  const shown = [];
  for (const p of [
    { busy: true, percent: 15.3, status: 'tran: 15.3%' },
    { busy: true, percent: 18.0, status: 'tran: 18%', memory: { points: 77702, signals: 70, projected_points: 434089 } },
    { busy: true, percent: 50, status: 'tran: 50%' },
    { busy: false, percent: null, status: '' },
  ]) {
    s = applyProgress(s, p, 'ngspice');
    const st = runStep(s, s.percent, null);
    shown.push(`${st.step} ${st.label}`);
  }
  assert.deepEqual(shown, ['5 Simulating', '5 Simulating', '5 Simulating', '6 Wrapping up']);
  // the built-in engine the same way
  let b = applyProgress({ percent: null, status: '', ngspice: false }, { busy: true, percent: 40, status: '' }, 'bs-engine');
  assert.equal(runStep(b, b.percent, null).label, 'Simulating');
  assert.equal(b.engineDone, false);
});
